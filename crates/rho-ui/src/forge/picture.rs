//! Pictures from the web that a forge's pages show: the people who post
//! and the images in a pull request's text. Each is fetched by the daemon
//! of the machine that reads the forge (`rho/forge/fetch`): the one
//! sure to reach it, as rho-ui itself may not.
//!
//! That machine may sit in a private network, and anyone who can comment
//! writes a PR's text, so rho fetches only from the forge's own hosts and
//! GitHub's image hosts, over https, and checks each redirect as it did
//! the first address. A fetch from the forge's own host is signed with the
//! token of the `gh` signed in there, as a picture in a private
//! repository's text needs; a person's picture is fetched without, so one
//! that needs a sign-in doesn't load, and the person's initials show
//! instead.

use std::sync::Arc;

use gpui_kit::{BackgroundExecutor, Image};
use rho_ui_core::Host;

use crate::attachments::ImagePreview;

/// The scheme and authority `url` starts with, as `https` and
/// `github.com`; none for a path, as `/a?to=https://b` is.
fn origin(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let named = !scheme.is_empty()
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'));
    named.then(|| {
        (
            scheme,
            rest.split(['/', '?', '#']).next().unwrap_or_default(),
        )
    })
}

/// The authority of an https `url`: its host, and port if it says one.
fn authority(url: &str) -> Option<&str> {
    origin(url)
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("https"))
        .map(|(_, authority)| authority)
}

/// The picture of a person at `url`, fetched through `host` from its own
/// host: the forge's API names it, as nobody who comments can.
///
/// # Errors
///
/// Says why when rho won't or can't fetch it, or it isn't an image rho-ui
/// draws.
pub(crate) async fn avatar(
    host: &Host,
    url: &str,
    executor: &BackgroundExecutor,
) -> Result<Arc<Image>, String> {
    let forge = authority(url).unwrap_or_default();
    let bytes = host
        .fetch(url, forge, None)
        .await
        .map_err(|why| why.to_string())?;
    executor.spawn(async move { drawn(bytes) }).await
}

/// `bytes` as the image they are, decoded once to tell that it draws: an
/// image whose header alone reads would show as an empty disc, where one
/// that fails shows its person's initials.
pub(crate) fn drawn(bytes: Vec<u8>) -> Result<Arc<Image>, String> {
    let preview = ImagePreview::from_forge(bytes)?;
    let image = preview.image();
    #[expect(clippy::disallowed_methods, reason = "from_forge takes no WebP")]
    image::load_from_memory(image.bytes()).map_err(|error| format!("It doesn't draw: {error}"))?;
    Ok(image)
}

/// For tests: pictures to fetch, served on this machine.
#[cfg(test)]
pub(crate) mod test {
    use std::{
        io::{BufRead as _, BufReader, Write as _},
        sync::{Arc, Mutex},
    };

    /// A server of pictures over HTTP on this machine, until the tests end.
    /// A path such as `/shot-640x320.png` gets a PNG of that size, `/gone`
    /// paths a 404, `/webp` paths a WebP called a PNG, `/login` paths a page
    /// to sign in on, and any other a 72 px PNG; each PNG of a colour of the
    /// path's own.
    pub(crate) struct Pictures {
        /// Such as `http://127.0.0.1:4000`.
        pub(crate) address: String,
        /// Each request's path.
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl Pictures {
        /// Each request's path, oldest first.
        pub(crate) fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }
    }

    /// The size a path such as `/shot-640x320.png` asks for.
    fn size(path: &str) -> Option<(u32, u32)> {
        let name = path.strip_suffix(".png")?;
        let (_, size) = name.rsplit_once('-')?;
        let (width, height) = size.split_once('x')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    }

    /// Starts a [`Pictures`].
    pub(crate) fn serve() -> Pictures {
        const COLOURS: [[u8; 4]; 3] = [
            [222, 120, 60, 255],
            [70, 140, 210, 255],
            [90, 170, 110, 255],
        ];
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(&stream).lines();
                // `GET /hubot.png HTTP/1.1`, then headers up to an empty line.
                let request = lines.next().unwrap().unwrap();
                for line in lines.by_ref() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let path = request.split(' ').nth(1).unwrap().to_owned();
                seen.lock().unwrap().push(path.clone());
                if path.starts_with("/gone") {
                    let head =
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    stream.write_all(head.as_bytes()).unwrap();
                    continue;
                }
                if path.starts_with("/login") {
                    let answer = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\
                                  Connection: close\r\n\r\n<html>";
                    stream.write_all(answer.as_bytes()).unwrap();
                    continue;
                }
                if path.starts_with("/webp") {
                    let mut webp = std::io::Cursor::new(Vec::new());
                    image::RgbaImage::new(72, 72)
                        .write_to(&mut webp, image::ImageFormat::WebP)
                        .unwrap();
                    let webp = webp.into_inner();
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\
                         Connection: close\r\n\r\n",
                        webp.len()
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(&webp).unwrap();
                    continue;
                }
                let (width, height) = size(&path).unwrap_or((72, 72));
                let colour = path.bytes().map(usize::from).sum::<usize>() % COLOURS.len();
                let picture = crate::attachments::png(width, height, COLOURS[colour]);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n",
                    picture.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(&picture).unwrap();
            }
        });
        Pictures { address, requests }
    }

    /// Serves pictures as [`serve`] does, and returns its address.
    pub(crate) fn serve_pictures() -> String {
        serve().address
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture cut short, whose header still reads, isn't one.
    #[test]
    fn a_picture_that_does_not_draw_fails() {
        let mut bytes = crate::attachments::png(72, 72, [0, 0, 0, 255]);
        bytes.truncate(bytes.len() / 2);
        assert!(
            ImagePreview::from_file(bytes.clone()).is_ok(),
            "its header reads"
        );
        assert!(drawn(bytes).is_err());
    }

    /// No picture here is a WebP, whatever its address or its server calls
    /// it; the same picture as a PNG draws.
    #[test]
    fn a_webp_is_not_drawn() {
        for (format, draws) in [
            (image::ImageFormat::Png, true),
            (image::ImageFormat::WebP, false),
        ] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(4, 4)
                .write_to(&mut bytes, format)
                .unwrap();
            assert_eq!(drawn(bytes.into_inner()).is_ok(), draws, "{format:?}");
        }
    }
}
