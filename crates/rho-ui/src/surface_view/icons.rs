//! The app's icons for the A2UI basic catalog's icon names.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{App, Styled as _};

pub(super) fn status(name: Option<&str>, cx: &App) -> Icon {
    Icon::new(name.map_or(Lucide::SquareDashed, lucide))
        .small()
        .text_color(match name {
            Some("error") => cx.theme().danger,
            Some("warning") => cx.theme().warning,
            Some("check") => cx.theme().success,
            _ => cx.theme().muted_foreground,
        })
}

/// The app's icon for an A2UI icon name; a name it has none for draws as
/// a dashed square.
pub(super) fn lucide(name: &str) -> Lucide {
    match name {
        "accountCircle" => Lucide::CircleUser,
        "add" => Lucide::Plus,
        "arrowBack" => Lucide::ArrowLeft,
        "arrowForward" => Lucide::ArrowRight,
        "attachFile" => Lucide::Paperclip,
        "calendarToday" => Lucide::Calendar,
        "call" | "phone" => Lucide::Phone,
        "camera" => Lucide::Camera,
        "check" => Lucide::Check,
        "close" => Lucide::X,
        "delete" => Lucide::Trash,
        "download" => Lucide::Download,
        "edit" => Lucide::Pencil,
        "event" => Lucide::CalendarDays,
        "error" => Lucide::CircleAlert,
        "fastForward" => Lucide::FastForward,
        "favorite" => Lucide::Heart,
        "favoriteOff" => Lucide::HeartOff,
        "folder" => Lucide::Folder,
        "help" => Lucide::CircleQuestionMark,
        "home" => Lucide::House,
        "info" => Lucide::Info,
        "locationOn" => Lucide::MapPin,
        "lock" => Lucide::Lock,
        "lockOpen" => Lucide::LockOpen,
        "mail" => Lucide::Mail,
        "menu" => Lucide::Menu,
        "moreVert" => Lucide::EllipsisVertical,
        "moreHoriz" => Lucide::Ellipsis,
        "notificationsOff" => Lucide::BellOff,
        "notifications" => Lucide::Bell,
        "pause" => Lucide::Pause,
        "payment" => Lucide::CreditCard,
        "person" => Lucide::User,
        "photo" => Lucide::Image,
        "play" => Lucide::Play,
        "print" => Lucide::Printer,
        "refresh" => Lucide::RotateCw,
        "rewind" => Lucide::Rewind,
        "search" => Lucide::Search,
        "send" => Lucide::Send,
        "settings" => Lucide::Settings,
        "share" => Lucide::Share2,
        "shoppingCart" => Lucide::ShoppingCart,
        "skipNext" => Lucide::SkipForward,
        "skipPrevious" => Lucide::SkipBack,
        "star" => Lucide::Star,
        "starHalf" => Lucide::StarHalf,
        "starOff" => Lucide::StarOff,
        "stop" => Lucide::Square,
        "upload" => Lucide::Upload,
        "visibility" => Lucide::Eye,
        "visibilityOff" => Lucide::EyeOff,
        "volumeDown" => Lucide::Volume1,
        "volumeMute" => Lucide::Volume,
        "volumeOff" => Lucide::VolumeX,
        "volumeUp" => Lucide::Volume2,
        "warning" => Lucide::TriangleAlert,
        _ => Lucide::SquareDashed,
    }
}
