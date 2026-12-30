use super::{lock, Arc, Dimensions, HostShell, KeptShell, Processor, Terminal, WriteLease};

impl Terminal {
    pub(super) async fn follow(&self, first: Option<(HostShell, WriteLease)>) {
        let Some(link) = self.machine.upgrade() else {
            return;
        };
        let mut changes = link.changes.subscribe();
        let mut parser: Processor = Processor::new();
        let mut offset = 0;
        let mut next = first.map(|(shell, lease)| (shell, lease, None));
        loop {
            if link.state().gone {
                return;
            }
            let (shell, lease, window) = if let Some(first) = next.take() {
                first
            } else {
                let Some(id) = &self.id else { return };
                changes.borrow_and_update();
                let Ok((daemon, lease)) = link.daemon_for_write(&link.id) else {
                    let _ = changes.changed().await;
                    continue;
                };
                let Some(shells) = daemon.shells() else {
                    return;
                };
                let Ok((shell, window)) = shells.attach(id.clone(), offset).await else {
                    if !shells.keeps_shells()
                        || matches!(shells.list().await,Ok(list) if !list.iter().any(|s|s.shell.id==*id))
                    {
                        return;
                    }
                    drop(lease);
                    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                    continue;
                };
                (shell, lease, Some(window))
            };
            let ended = self.read(shell, &mut parser, &mut offset, window).await;
            drop(lease);
            if ended || self.id.is_none() {
                return;
            }
        }
    }

    async fn read(
        &self,
        mut shell: HostShell,
        parser: &mut Processor,
        offset: &mut u64,
        window: Option<KeptShell>,
    ) -> bool {
        let replay = window.as_ref().map_or(0, |w| w.next);
        if window.is_some() {
            let screen = lock(&self.screen);
            shell.control.resize(
                u16::try_from(screen.columns()).unwrap_or(u16::MAX),
                u16::try_from(screen.screen_lines()).unwrap_or(u16::MAX),
            );
        }
        *lock(&self.control) = Some(shell.control);
        if window.is_some() {
            *lock(&self.input) = Some(Arc::new(shell.input.clone()));
            self.changed.send_replace(());
        }
        loop {
            let next = if let Some(deadline) = parser.sync_timeout().sync_timeout() {
                tokio::time::timeout_at(deadline.into(), shell.output.recv_at()).await
            } else {
                Ok(shell.output.recv_at().await)
            };
            let mut screen = lock(&self.screen);
            match next {
                Ok(Some((at, bytes))) => {
                    if at > *offset {
                        *parser = Processor::new();
                        if let Some(modes) = window
                            .as_ref()
                            .filter(|w| w.first == at)
                            .and_then(|w| w.modes.as_ref())
                        {
                            parser.advance(
                                &mut *screen,
                                b"\x1b[?1;25;1049;1000;1002;1003;1004;1005;1006;2004l",
                            );
                            for mode in modes {
                                parser.advance(&mut *screen, format!("\x1b[?{mode}h").as_bytes());
                            }
                        }
                        parser.advance(
                            &mut *screen,
                            b"\r\n\x1b[2mSome output was missed\x1b[0m\r\n",
                        );
                    }
                    let split = usize::try_from(replay.saturating_sub(at))
                        .unwrap_or(usize::MAX)
                        .min(bytes.len());
                    let (history, live) = bytes.split_at(split);
                    parser.advance(&mut *screen, history);
                    // A synchronized redraw can buffer queries through a later live
                    // write. Flush history while replies are still disabled.
                    if !history.is_empty()
                        && at + u64::try_from(split).unwrap_or_default() == replay
                    {
                        parser.stop_sync(&mut *screen);
                    }
                    if !live.is_empty() {
                        *lock(&self.replies) = Some(shell.input.clone());
                        parser.advance(&mut *screen, live);
                        lock(&self.replies).take();
                    }
                    *offset = at + u64::try_from(bytes.len()).unwrap_or_default();
                }
                Err(_) => parser.stop_sync(&mut *screen),
                Ok(None) => {
                    parser.stop_sync(&mut *screen);
                    break;
                }
            }
            self.changed.send_replace(());
        }
        lock(&self.control).take();
        lock(&self.input).take();
        self.changed.send_replace(());
        shell.ended.wait().await.is_ok()
    }
}
