//! The icon each machine shows beside its label: one of [`MachineIcon`]'s
//! 32, chosen on Settings → Machines, else [`MachineIcon::default_for`] the
//! machine. The settings file keeps a chosen one by its Lucide name.

use gpui_kit::assets::{IconName as Lucide, IconNamed};
use gpui_kit::component::{Icon, Sizable as _, Size};
use gpui_kit::{Hsla, SharedString};

use crate::machines::MachineId;
use crate::status_mark::{Mark, StatusMark};

/// An icon a machine can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MachineIcon {
    Laptop,
    Desktop,
    Tower,
    Server,
    RackUnit,
    Database,
    Cloud,
    Globe,
    Container,
    VirtualMachine,
    Cluster,
    Cpu,
    Gpu,
    Board,
    Embedded,
    Terminal,
    Home,
    Office,
    Work,
    School,
    Lab,
    Robot,
    Gaming,
    Phone,
    Circle,
    Square,
    Triangle,
    Hexagon,
    Diamond,
    Star,
    Bolt,
    Heart,
}

/// Every icon, in the groups Settings → Machines offers them in.
pub(crate) const GROUPS: [(&str, [MachineIcon; 8]); 4] = {
    use MachineIcon::*;
    [
        (
            "Computers",
            [
                Laptop, Desktop, Tower, Server, RackUnit, Database, Cloud, Globe,
            ],
        ),
        (
            "Virtual, boards and compute",
            [
                Container,
                VirtualMachine,
                Cluster,
                Cpu,
                Gpu,
                Board,
                Embedded,
                Terminal,
            ],
        ),
        (
            "Places and roles",
            [Home, Office, Work, School, Lab, Robot, Gaming, Phone],
        ),
        (
            "Shapes",
            [
                Circle, Square, Triangle, Hexagon, Diamond, Star, Bolt, Heart,
            ],
        ),
    ]
};

impl MachineIcon {
    /// What a machine shows until one is chosen: this machine a laptop,
    /// any other a server, as is the one a page's server runs on.
    pub(crate) fn default_for(machine: &MachineId) -> Self {
        if crate::workspaces::reads_here(machine) {
            Self::Laptop
        } else {
            Self::Server
        }
    }

    /// The one the settings file names `name`, its Lucide name.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        GROUPS
            .iter()
            .flat_map(|(_, icons)| icons)
            .copied()
            .find(|icon| icon.name() == name)
    }

    /// Its Lucide name, as the settings file keeps it.
    pub(crate) fn name(self) -> &'static str {
        self.parts().0
    }

    /// What its tooltip and assistive technology call it.
    pub(crate) fn title(self) -> &'static str {
        self.parts().2
    }

    pub(crate) fn lucide(self) -> Lucide {
        self.parts().1
    }

    /// Its Lucide name, its glyph and its title. Each glyph must be in
    /// `ExtraIcons` (`main.rs`) or GPUI Kit's default bundle.
    fn parts(self) -> (&'static str, Lucide, &'static str) {
        use MachineIcon::*;
        match self {
            Laptop => ("laptop", Lucide::Laptop, "Laptop"),
            Desktop => ("monitor", Lucide::Monitor, "Desktop"),
            Tower => ("pc-case", Lucide::PcCase, "Tower"),
            Server => ("server", Lucide::Server, "Server"),
            RackUnit => ("hard-drive", Lucide::HardDrive, "Rack unit or NAS"),
            Database => ("database", Lucide::Database, "Database"),
            Cloud => ("cloud", Lucide::Cloud, "Cloud"),
            Globe => ("globe", Lucide::Globe, "Globe"),
            Container => ("container", Lucide::Container, "Container"),
            VirtualMachine => ("box", Lucide::Box, "Virtual machine"),
            Cluster => ("layers", Lucide::Layers, "Cluster"),
            Cpu => ("cpu", Lucide::Cpu, "CPU box"),
            Gpu => ("gpu", Lucide::Gpu, "GPU box"),
            Board => ("circuit-board", Lucide::CircuitBoard, "Board, such as a Pi"),
            Embedded => ("microchip", Lucide::Microchip, "Embedded"),
            Terminal => ("square-terminal", Lucide::SquareTerminal, "Terminal"),
            Home => ("house", Lucide::House, "Home"),
            Office => ("building-2", Lucide::Building2, "Office"),
            Work => ("briefcase", Lucide::Briefcase, "Work"),
            School => ("graduation-cap", Lucide::GraduationCap, "School"),
            Lab => ("flask-conical", Lucide::FlaskConical, "Lab"),
            Robot => ("bot", Lucide::Bot, "Robot"),
            Gaming => ("gamepad-2", Lucide::Gamepad2, "Gaming"),
            Phone => ("smartphone", Lucide::Smartphone, "Phone or tablet"),
            Circle => ("circle", Lucide::Circle, "Circle"),
            Square => ("square", Lucide::Square, "Square"),
            Triangle => ("triangle", Lucide::Triangle, "Triangle"),
            Hexagon => ("hexagon", Lucide::Hexagon, "Hexagon"),
            Diamond => ("diamond", Lucide::Diamond, "Diamond"),
            Star => ("star", Lucide::Star, "Star"),
            Bolt => ("zap", Lucide::Zap, "Bolt"),
            Heart => ("heart", Lucide::Heart, "Heart"),
        }
    }

    /// Its glyph at `size`, marked with a dot of `status`, the colour that
    /// says how the machine's connection is doing.
    pub(crate) fn with_status(self, size: Size, status: Hsla) -> StatusMark {
        StatusMark::new(Icon::new(self.lucide()).with_size(size), Mark::Dot(status))
    }
}

/// Lets Kit's `Icon` and icon setters take a [`MachineIcon`] as they take
/// one of its own.
impl IconNamed for MachineIcon {
    fn path(self) -> SharedString {
        self.lucide().path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each icon has a name of its own, which reads back as it.
    #[test]
    fn every_icon_reads_back_from_its_name() {
        let icons: Vec<MachineIcon> = GROUPS.iter().flat_map(|(_, icons)| *icons).collect();
        for icon in &icons {
            assert_eq!(MachineIcon::from_name(icon.name()), Some(*icon));
            // The settings file keeps the Lucide name of the glyph it draws.
            let path = format!("icons/{}.svg", icon.name());
            assert_eq!(icon.lucide().path().as_ref(), path, "{icon:?}");
        }
        let mut names: Vec<&str> = icons.iter().map(|icon| icon.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), icons.len(), "no two icons share a name");
    }
}
