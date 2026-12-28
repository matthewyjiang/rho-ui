//! A program with all it starts, which end together when it is cut short.

use std::io;

use async_process::{Child, Command};

/// A running program and its children. Dropping this ends them all;
/// [`Tree::leave`] lets what is left live on. On Unix they are the
/// program's process group, which a child can leave, on Windows a job.
pub(super) struct Tree(Option<imp::Tree>);

impl Tree {
    /// Starts `command` as the first of a tree.
    pub(super) fn start(command: std::process::Command) -> io::Result<(Child, Self)> {
        imp::start(command).map(|(child, tree)| (child, Self(Some(tree))))
    }

    /// The program is over: its children, such as a browser it opened, are
    /// the user's.
    pub(super) fn leave(mut self) {
        self.0 = None;
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if let Some(tree) = &self.0 {
            tree.end();
        }
    }
}

/// `command` with its input and output piped. `Command::from` forgets
/// those set before it.
fn piped(command: std::process::Command) -> Command {
    use async_process::Stdio;

    let mut command = Command::from(command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    command
}

#[cfg(unix)]
mod imp {
    use std::{io, os::unix::process::CommandExt as _};

    use async_process::Child;

    /// The process that leads the group.
    pub(super) struct Tree(libc::pid_t);

    pub(super) fn start(mut command: std::process::Command) -> io::Result<(Child, Tree)> {
        command.process_group(0);
        let child = super::piped(command).spawn()?;
        let leader = libc::pid_t::try_from(child.id()).expect("the OS gave it as a pid_t");
        Ok((child, Tree(leader)))
    }

    impl Tree {
        pub(super) fn end(&self) {
            // SAFETY: it takes no pointer. The group is the program's own.
            unsafe { libc::killpg(self.0, libc::SIGKILL) };
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::{
        io,
        os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
        ptr,
    };

    use async_process::Child;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
    };

    /// The job, which each process a member starts is in too.
    pub(super) struct Tree(OwnedHandle);

    pub(super) fn start(command: std::process::Command) -> io::Result<(Child, Tree)> {
        // SAFETY: both pointers may be null: no attributes and no name.
        let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the job was just made, and nothing else holds it.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let child = super::piped(command).spawn()?;
        // The program is still loading: what it starts before it is in the job
        // would live on, but none had a child within 10 ms. This fails only
        // for one that is over already.
        // SAFETY: both handles are open.
        unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) };
        Ok((child, Tree(job)))
    }

    impl Tree {
        pub(super) fn end(&self) {
            // SAFETY: the handle is open.
            unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
        }
    }
}
