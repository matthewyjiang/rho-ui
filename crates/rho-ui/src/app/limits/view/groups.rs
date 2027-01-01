use gpui_kit::SharedString;

use super::{MachineId, Source};

pub(super) struct Provider<'a> {
    pub name: &'a str,
    pub rows: Vec<Member<'a>>,
}

pub(super) struct Member<'a> {
    pub machine: &'a MachineId,
    pub label: SharedString,
    /// Whether it needs no name: the page shows one machine, which reads it
    /// once.
    pub is_plain: bool,
    pub index: usize,
    pub source: &'a Source,
}

impl<'a> Provider<'a> {
    pub(super) fn add(providers: &mut Vec<Self>, member: Member<'a>) {
        let name = member.source.row.label();
        if let Some(provider) = providers.iter_mut().find(|p| p.name == name) {
            provider.rows.push(member);
        } else {
            providers.push(Self {
                name,
                rows: vec![member],
            });
        }
    }
}
