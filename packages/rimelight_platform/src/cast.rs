//! Casting to a TV or speaker on the network (UPnP / DLNA MediaRenderer), without the system's own panel: a file, or the app's
//! window as a live picture. The devices are found with SSDP, the file or the picture is served over HTTP from this PC, and the
//! device is told to play it (AVTransport SOAP calls). Only that device is served. No unsafe code.
//!
//! Every app has the cast button in its title bar (rimelight_shell's `window-frame.slint`).
//! [`wire_cast!`](crate::wire_cast) answers the markup's `CastCtl` global with the functions here. Windows, macOS and Linux only.

use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const SSDP_ADDR: &str = "239.255.255.250:1900";
const RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
const AVT: &str = "urn:schemas-upnp-org:service:AVTransport:1";

/// What a live picture is to a device: a stream it can't seek in, made as it plays.
const LIVE_MIME: &str = "video/mpeg";
const LIVE_FEATURES: &str =
    "DLNA.ORG_OP=00;DLNA.ORG_CI=1;DLNA.ORG_FLAGS=01700000000000000000000000000000";

/// Sends a live picture until the flag is set or the connection ends: `rimelight_media::stream_live`. The last argument draws one
/// frame: a width, a height, and BGRA rows from the top.
pub type Encode = fn(
    Box<dyn Write + Send>,
    &AtomicBool,
    &mut dyn FnMut(&mut dyn FnMut(u32, u32, &[u8])),
) -> Result<(), String>;

/// What is cast.
#[derive(Clone)]
enum Source {
    File(PathBuf),
    /// The window with this handle (an `HWND`).
    Window(isize, Encode),
}

/// One cast, as the server serves it.
#[derive(Clone)]
struct Cast {
    source: Source,
    /// The device it is for. No other one on the network gets it.
    device: IpAddr,
    /// Set when the cast ends: a live picture stops.
    over: Arc<AtomicBool>,
}

#[derive(Clone)]
struct Device {
    name: String,
    /// The AVTransport control URL (SOAP).
    control: String,
}

/// What the cast panel shows.
#[derive(Clone, Default)]
pub struct View {
    pub searching: bool,
    /// A search has ended, so "nothing found" can be told from "still searching".
    pub searched: bool,
    /// The names of the devices found.
    pub devices: Vec<String>,
    /// The file that is open in the app; empty when there is none, and a pick casts the window.
    pub file: String,
    /// The device that is cast to; empty when not casting.
    pub casting_to: String,
    pub playing: bool,
    /// The window is cast: a live picture has no pause.
    pub live: bool,
}

/// The app's side of the panel. [`wire_cast!`](crate::wire_cast) makes it.
pub struct Host {
    /// Draws the panel.
    pub show: Box<dyn Fn(&View)>,
    /// The file that is open in the app, if there is one to cast.
    pub open_file: Box<dyn Fn() -> Option<PathBuf>>,
    /// The handle of the app's window, where it can be cast.
    pub window: Box<dyn Fn() -> Option<isize>>,
    pub encode: Encode,
    /// Tells the person that something failed: a title, and the reason.
    pub failed: Box<dyn Fn(String, String)>,
}

#[derive(Default)]
struct State {
    host: Option<Rc<Host>>,
    view: View,
    devices: Vec<Device>,
    /// The control URL of the device that is cast to.
    target: Option<String>,
}

thread_local! {
    // UI thread only: the last search and the cast in progress.
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// This PC's server: one listener, serving whatever is cast now.
struct Server {
    port: u16,
    ip: String,
    cast: Arc<Mutex<Option<Cast>>>,
}

static SERVER: OnceLock<Server> = OnceLock::new();

/// Sets the window the panel is in.
pub fn attach(host: Host) {
    STATE.with(|s| s.borrow_mut().host = Some(Rc::new(host)));
}

fn host() -> Option<Rc<Host>> {
    STATE.with(|s| s.borrow().host.clone())
}

/// Changes what the panel shows, and draws it.
fn update(change: impl FnOnce(&mut State)) {
    let (host, view) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        change(&mut s);
        (s.host.clone(), s.view.clone())
    });
    if let Some(host) = host {
        (host.show)(&view);
    }
}

fn failed(title: impl Into<String>, reason: impl Into<String>) {
    if let Some(host) = host() {
        (host.failed)(title.into(), reason.into());
    }
}

/// Runs `work` on a thread of its own, then `done` with its result on the UI thread.
fn run<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + Send + 'static,
) {
    std::thread::spawn(move || {
        let result = work();
        let _ = slint::invoke_from_event_loop(move || done(result));
    });
}

/// Searches for devices in the background; the list fills in when the search ends.
pub fn refresh() {
    let file = host()
        .and_then(|h| (h.open_file)())
        .map(|p| file_name(&p))
        .unwrap_or_default();
    update(|s| {
        s.view.file = file;
        s.view.searching = true;
        s.view.searched = false;
    });
    run(discover, |devices| {
        update(|s| {
            s.view.devices = devices.iter().map(|d| d.name.clone()).collect();
            s.view.searching = false;
            s.view.searched = true;
            s.devices = devices;
        });
    });
}

/// Casts to the device picked in the list: the file that is open, or else the window.
pub fn pick(index: usize) {
    let Some(host) = host() else { return };
    let Some(device) = STATE.with(|s| s.borrow().devices.get(index).cloned()) else {
        return;
    };
    let window = || Some(Source::Window((host.window)()?, host.encode));
    let Some(source) = (host.open_file)().map(Source::File).or_else(window) else {
        failed(
            "Nothing to cast",
            "Open a picture, video or song. The window itself can be cast on Windows only.",
        );
        return;
    };
    let Device { name, control } = device;
    let live = matches!(source, Source::Window(..));
    let address = control.clone();
    run(
        move || send(&address, source),
        move |result| match result {
            Ok(()) => update(|s| {
                s.view.casting_to = name;
                s.view.playing = true;
                s.view.live = live;
                s.target = Some(control);
            }),
            Err(e) => failed(format!("Could not cast to {name}"), e),
        },
    );
}

/// Serves `source` and has the device play it. Waits for its answers.
fn send(control: &str, source: Source) -> Result<(), String> {
    let server = server().ok_or("This PC could not serve it on the network.")?;
    let (file, title, mime, features) = match &source {
        Source::File(path) => (url_name(path), file_name(path), mime_of(path), "*"),
        Source::Window(..) => (
            "window.ts".to_string(),
            "Rimelight".to_string(),
            LIVE_MIME,
            LIVE_FEATURES,
        ),
    };
    let url = format!("http://{}:{}/{file}", server.ip, server.port);
    server.set(Some(Cast {
        source,
        device: address_of(control)?.ip(),
        over: Arc::default(),
    }));
    let result =
        set_uri(control, &url, &didl(&url, &title, mime, features)).and_then(|()| av_play(control));
    if result.is_err() {
        server.set(None);
    }
    result
}

impl Server {
    /// Serves another cast, or none. The one before ends.
    fn set(&self, cast: Option<Cast>) {
        let mut now = self.cast.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(before) = std::mem::replace(&mut *now, cast) {
            before.over.store(true, Relaxed);
        }
    }
}

/// The handle of a window that can be cast (Windows).
pub fn window_handle(window: &slint::Window) -> Option<isize> {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
        use slint::winit_030::WinitWindowAccessor as _;
        window
            .with_winit_window(|w| match w.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
                _ => None,
            })
            .flatten()
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

fn target() -> Option<(String, bool)> {
    STATE.with(|s| {
        let s = s.borrow();
        s.target.clone().map(|control| (control, s.view.playing))
    })
}

/// Pause, or play again, on the device.
pub fn toggle_play() {
    let Some((control, playing)) = target() else {
        return;
    };
    run(
        move || {
            if playing {
                av_pause(&control)
            } else {
                av_play(&control)
            }
        },
        move |result| match result {
            Ok(()) => update(|s| s.view.playing = !playing),
            Err(e) if playing => failed("Could not pause the cast", e),
            Err(e) => failed("Could not play the cast", e),
        },
    );
}

/// Stops the device and forgets the cast.
pub fn stop() {
    let Some((control, _)) = target() else {
        return;
    };
    run(
        move || {
            let result = av_stop(&control);
            if let Some(server) = SERVER.get() {
                server.set(None);
            }
            result
        },
        |result| {
            update(|s| {
                s.target = None;
                s.view.casting_to.clear();
                s.view.playing = false;
                s.view.live = false;
            });
            if let Err(e) = result {
                failed("Could not stop the cast", e);
            }
        },
    );
}

/// Answers the `CastCtl` global (`$ctl`) of the window `$ui`: picking a device shows the app's window on it (Windows only: the button
/// is hidden elsewhere). An app that opens media gives `$open_file`, the picture, song or video that is open in it
/// (`Fn() -> Option<PathBuf>`): that file is cast instead when there is one. The app needs `slint`, `rimelight_media` and
/// `rimelight_ui_kit` as dependencies: failures are announced as toasts. Call it once.
#[macro_export]
macro_rules! wire_cast {
    ($ui:expr, $ctl:ty) => {{
        use slint::ComponentHandle as _;
        $crate::wire_cast!($ui, $ctl, || None);
        $ui.global::<$ctl>().set_available(cfg!(windows));
    }};
    ($ui:expr, $ctl:ty, $open_file:expr) => {{
        use slint::ComponentHandle as _;
        let ui = &$ui;
        let (weak, window) = (ui.as_weak(), ui.as_weak());
        $crate::cast::attach($crate::cast::Host {
            show: Box::new(move |view| {
                let Some(ui) = weak.upgrade() else { return };
                let ctl = ui.global::<$ctl>();
                let names: Vec<slint::SharedString> = view
                    .devices
                    .iter()
                    .map(|name| name.as_str().into())
                    .collect();
                ctl.set_devices(slint::ModelRc::new(slint::VecModel::from(names)));
                ctl.set_searching(view.searching);
                ctl.set_searched(view.searched);
                ctl.set_file(view.file.as_str().into());
                ctl.set_casting_to(view.casting_to.as_str().into());
                ctl.set_playing(view.playing);
                ctl.set_live(view.live);
            }),
            open_file: Box::new($open_file),
            window: Box::new(move || $crate::cast::window_handle(window.upgrade()?.window())),
            encode: rimelight_media::stream_live,
            failed: Box::new(|title, reason| {
                use rimelight_ui_kit::toast::{Toast, Tone, announce_toast};
                let mut toast = Toast::new(Tone::Danger, title, "Close");
                toast.description = reason;
                announce_toast(toast);
            }),
        });
        let ctl = ui.global::<$ctl>();
        ctl.on_refresh($crate::cast::refresh);
        ctl.on_pick(|index| $crate::cast::pick(index.max(0) as usize));
        ctl.on_pause($crate::cast::toggle_play);
        ctl.on_stop($crate::cast::stop);
        ctl.on_system_cast($crate::open_cast_panel);
        ctl.set_has_system_cast(cfg!(windows));
        ctl.set_available(true);
    }};
}

fn server() -> Option<&'static Server> {
    if let Some(s) = SERVER.get() {
        return Some(s);
    }
    let listener = TcpListener::bind("0.0.0.0:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    let ip = lan_ip()?;
    let cast = Arc::new(Mutex::new(None));
    let shared = Arc::clone(&cast);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || {
                let _ = serve(stream, &shared);
            });
        }
    });
    let _ = SERVER.set(Server { port, ip, cast });
    SERVER.get()
}

/// This PC's address on the LAN. Connecting a UDP socket sends nothing; it only picks the route.
fn lan_ip() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

/// Answers one HTTP request of the device that is cast to: the file, with Range support for seeking, or the live picture.
fn serve(mut stream: TcpStream, shared: &Mutex<Option<Cast>>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
        if stream.read(&mut byte)? == 0 {
            break;
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let method = text.split_whitespace().next().unwrap_or("GET").to_string();
    let cast = shared.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let asking = stream.peer_addr()?.ip();
    let Some(cast) = cast.filter(|c| c.device == asking) else {
        return stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    };
    let path = match cast.source {
        Source::File(path) => path,
        Source::Window(handle, encode) => {
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {LIVE_MIME}\r\nAccept-Ranges: none\r\ntransferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: {LIVE_FEATURES}\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(reply.as_bytes())?;
            if method != "HEAD" {
                show_window(stream, handle, encode, &cast.over);
            }
            return Ok(());
        }
    };
    let Ok(mut file) = std::fs::File::open(&path) else {
        return stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    };
    let total = file.metadata()?.len();
    let (start, end, partial) = match header(&text, "range").and_then(|r| parse_range(&r, total)) {
        Some((s, e)) => (s, e, true),
        None => (0, total.saturating_sub(1), false),
    };
    let len = if total == 0 { 0 } else { end - start + 1 };
    let status = if partial {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let mut reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\n",
        mime_of(&path)
    );
    if partial {
        reply.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
    }
    reply.push_str("transferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: *\r\nConnection: close\r\n\r\n");
    stream.write_all(reply.as_bytes())?;
    if method == "HEAD" || len == 0 {
        return Ok(());
    }
    file.seek(SeekFrom::Start(start))?;
    let mut left = len;
    let mut buf = vec![0u8; 64 * 1024];
    while left > 0 {
        let want = left.min(buf.len() as u64) as usize;
        let n = file.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}

/// Sends the window to the device as a live picture, until the cast ends or the device goes away.
#[cfg(windows)]
fn show_window(stream: TcpStream, handle: isize, encode: Encode, over: &AtomicBool) {
    let mut window = crate::win32::WindowGrabber::new(handle);
    let result = encode(Box::new(stream), over, &mut |draw| {
        if let Some((w, h, pixels)) = window.grab() {
            draw(w, h, pixels);
        }
    });
    if let Err(reason) = result {
        crate::log_line(&format!("the live picture of the window ended: {reason}"));
    }
}

/// No window can be cast here (`window_handle` gives none).
#[cfg(not(windows))]
fn show_window(_: TcpStream, _: isize, _: Encode, _: &AtomicBool) {}

/// "bytes=a-b", "bytes=a-" or "bytes=-n" (the first range only) as an inclusive start and end.
fn parse_range(range: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = range
        .trim()
        .strip_prefix("bytes=")?
        .split(',')
        .next()?
        .trim();
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (total.saturating_sub(n), total - 1)
    } else {
        let s: u64 = a.parse().ok()?;
        let e = if b.is_empty() {
            total - 1
        } else {
            b.parse::<u64>().ok()?.min(total - 1)
        };
        (s, e)
    };
    (start <= end && start < total).then_some((start, end))
}

/// Finds the renderers on the network: sends an SSDP search and reads the answers for about 3 seconds.
fn discover() -> Vec<Device> {
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return Vec::new();
    };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(250)));
    let search = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {SSDP_ADDR}\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {RENDERER}\r\n\r\n"
    );
    for _ in 0..3 {
        let _ = socket.send_to(search.as_bytes(), SSDP_ADDR);
    }
    let mut locations: Vec<String> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        let Ok((n, _)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let answer = String::from_utf8_lossy(&buf[..n]);
        if let Some(location) = header(&answer, "location")
            && !locations.contains(&location)
        {
            locations.push(location);
        }
    }
    locations.iter().filter_map(|l| describe(l)).collect()
}

/// Reads a device description: its name and the AVTransport control URL.
fn describe(location: &str) -> Option<Device> {
    let reply = http("GET", location, &[], &[]).ok()?;
    if reply.status != 200 {
        return None;
    }
    let xml = String::from_utf8_lossy(&reply.body).into_owned();
    let name = tag(&xml, "friendlyName").unwrap_or_else(|| origin(location));
    let base = tag(&xml, "URLBase").unwrap_or_else(|| location.to_string());
    let service = xml.find("service:AVTransport:")?;
    let control = tag(&xml[service..], "controlURL")?;
    Some(Device {
        name,
        control: resolve(&base, &control),
    })
}

/// The text between <name> and </name>.
fn tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&format!("</{name}>"))?;
    Some(xml[start..end].trim().to_string())
}

/// The value of a header (the name is matched without case).
fn header(message: &str, name: &str) -> Option<String> {
    message.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().to_string())
    })
}

/// "http://host:port" of a URL.
fn origin(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("http", url));
    let host = rest.split('/').next().unwrap_or(rest);
    format!("{scheme}://{host}")
}

/// A control URL from a device description: absolute, or relative to URLBase (or the description's own address).
fn resolve(base: &str, rel: &str) -> String {
    if rel.contains("://") {
        return rel.to_string();
    }
    let o = origin(base);
    if rel.starts_with('/') {
        return format!("{o}{rel}");
    }
    let path = base.get(o.len()..).unwrap_or("");
    let dir = path.rfind('/').map_or("", |i| &path[..i]);
    format!("{o}{dir}/{rel}")
}

/// Where the host of an http URL is (port 80 when it names none).
fn address_of(url: &str) -> Result<SocketAddr, String> {
    let rest = url.strip_prefix("http://").ok_or("not an http address")?;
    let host = rest.split('/').next().unwrap_or(rest);
    let found = if host.contains(':') {
        host.to_socket_addrs()
    } else {
        (host, 80).to_socket_addrs()
    };
    found
        .map_err(|e| e.to_string())?
        .next()
        .ok_or_else(|| "no address".into())
}

struct Reply {
    status: u16,
    body: Vec<u8>,
}

/// A small HTTP/1.1 client: one request on a new connection (Connection: close).
fn http(method: &str, url: &str, headers: &[(&str, String)], body: &[u8]) -> Result<Reply, String> {
    let rest = url.strip_prefix("http://").ok_or("not an http address")?;
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let addr = address_of(url)?;
    let mut stream =
        TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        request.push_str(&format!("{k}: {v}\r\n"));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.write_all(body).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    // A timeout after the answer arrived still leaves the answer in `raw`.
    let _ = stream.read_to_end(&mut raw);
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("no answer")?;
    let status_line = String::from_utf8_lossy(&raw[..split]);
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("bad answer")?;
    Ok(Reply {
        status,
        body: raw[split + 4..].to_vec(),
    })
}

/// One AVTransport action with its arguments (XML), as a SOAP call.
fn soap(control: &str, action: &str, args: &str) -> Result<(), String> {
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{AVT}"><InstanceID>0</InstanceID>{args}</u:{action}></s:Body></s:Envelope>"#
    );
    let headers = [
        ("Content-Type", "text/xml; charset=\"utf-8\"".to_string()),
        ("SOAPACTION", format!("\"{AVT}#{action}\"")),
    ];
    let reply = http("POST", control, &headers, body.as_bytes())?;
    if reply.status == 200 {
        Ok(())
    } else {
        Err(format!("{action} failed (HTTP {})", reply.status))
    }
}

fn set_uri(control: &str, url: &str, meta: &str) -> Result<(), String> {
    let args = format!(
        "<CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
        esc(url),
        esc(meta)
    );
    soap(control, "SetAVTransportURI", &args)
}

fn av_play(control: &str) -> Result<(), String> {
    soap(control, "Play", "<Speed>1</Speed>")
}

fn av_pause(control: &str) -> Result<(), String> {
    soap(control, "Pause", "")
}

fn av_stop(control: &str) -> Result<(), String> {
    soap(control, "Stop", "")
}

/// Jumps to a time (seconds from the current position). Kept for remote control; no button uses it yet.
#[allow(dead_code)]
fn av_seek(control: &str, secs: u64) -> Result<(), String> {
    let target = format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    soap(
        control,
        "Seek",
        &format!("<Unit>REL_TIME</Unit><Target>{target}</Target>"),
    )
}

/// The DIDL-Lite description that goes with the URL (title and protocol info).
fn didl(url: &str, title: &str, mime: &str, features: &str) -> String {
    let class = if mime.starts_with("audio/") {
        "object.item.audioItem"
    } else if mime.starts_with("image/") {
        "object.item.imageItem"
    } else {
        "object.item.videoItem"
    };
    format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="0" parentID="-1" restricted="1"><dc:title>{}</dc:title><upnp:class>{class}</upnp:class><res protocolInfo="http-get:*:{mime}:{features}">{}</res></item></DIDL-Lite>"#,
        esc(title),
        esc(url)
    )
}

/// XML text escaping.
fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Media")
        .to_string()
}

/// The file name in the URL, percent-encoded (the extension stays, so the device knows the type).
fn url_name(path: &Path) -> String {
    file_name(path)
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn mime_of(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "m4a" => "audio/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "mpg" | "mpeg" => "video/mpeg",
        "ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "aac" => "audio/aac",
        "wma" => "audio/x-ms-wma",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => "application/octet-stream",
    }
}
