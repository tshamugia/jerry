//! Windows' notifications (toasts) in the Notification Center, and the app identity (AUMID) they
//! and the taskbar go by (#62).
//!
//! - **AUMID.** Jerry's is its identifier, `io.github.tshamugia.jerry`. Tauri's installer puts it
//!   on the Start menu shortcut, which gives the notifications Jerry's name and icon.
//!   [`set_app_id`] gives the process the same one before any window exists, so the taskbar
//!   counts Jerry's windows as the pinned shortcut's, however Jerry was started. A dev build has
//!   no shortcut: it registers its name and icon itself (`Toasts::start`'s `shown_as`).
//! - **Clicks** reach Jerry through a COM activator ([`activator`]): Windows calls it for a click
//!   on the popup and in the Notification Center alike, which a notification's own `Activated`
//!   event doesn't cover for an unpackaged app. Its class is registered under
//!   `HKCU\Software\Classes\CLSID` with `jerry.exe` as its server, and named as the AUMID's
//!   `CustomActivator` under `HKCU\Software\Classes\AppUserModelId`. While Jerry runs, its class
//!   object takes the call; otherwise Windows starts `jerry.exe -Embedding` first. A click names
//!   its notification by tag (the toast's `launch`): one of the last few shown gets its own
//!   handler, any other (an earlier run's) brings Jerry to the front.
//! - **The thread.** All of it lives on a thread of its own in the MTA, started with Jerry, so
//!   the activator is registered before a click from an earlier run can arrive. The MTA calls
//!   the activator on an RPC thread, and nothing here has to pump messages.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jerry_core::JerryError;
use jerry_core::job::run_job;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastFailedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier,
};
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_POINTER};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoInitializeEx, CoRegisterClassObject,
    IClassFactory, IClassFactory_Impl, REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Notifications::{
    INotificationActivationCallback, INotificationActivationCallback_Impl,
    NOTIFICATION_USER_INPUT_DATA,
};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::{BOOL, GUID, HSTRING, IUnknown, Interface, PCWSTR, Ref, implement, w};

/// How many shown notifications keep their own click handler.
const KEPT: usize = 32;

/// The group of every notification Jerry shows; a later one with the same tag replaces the
/// earlier one in the Notification Center.
const GROUP: &str = "jerry";

/// A title and one line under it, as text: the toast's XML is built around them, never from
/// them. `launch` gets the tag, which a click hands to the activator.
const TEMPLATE: &str = r#"<toast launch=""><visual><binding template="ToastGeneric"><text/><text/></binding></visual></toast>"#;

/// Gives this process `app_id` as its AUMID. Call it once, before the first window exists.
pub fn set_app_id(app_id: &str) -> Result<(), JerryError> {
    // SAFETY: a valid, NUL-terminated string that outlives the call.
    unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(app_id)) }?;
    Ok(())
}

/// Whether a window of this process is the one in front, the one the keyboard goes to: one of
/// Jerry's windows, or a dialog of its own (a context menu, a Shell dialog).
pub fn in_front() -> bool {
    // SAFETY: no arguments.
    let window = unsafe { GetForegroundWindow() };
    if window.is_invalid() {
        return false;
    }
    let mut process = 0;
    // SAFETY: `window` is a window handle (one gone meanwhile just gives 0) and `process` a
    // writable u32 for the id.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut process)) };
    process == std::process::id()
}

/// The class id of the notification activator for `app_id`, the same on every start: the
/// installed Jerry's is fixed (the uninstaller deletes its key), and each dev build gets its own,
/// so a click never starts another build's `jerry.exe`.
pub fn activator(app_id: &str) -> GUID {
    // FNV-1a, 64-bit: stable across Rust versions, unlike `DefaultHasher`.
    let hash = app_id
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    // "Jerr", "yT", "oa": any fixed prefix would do.
    GUID {
        data1: 0x4a65_7272,
        data2: 0x7954,
        data3: 0x6f61,
        data4: hash.to_be_bytes(),
    }
}

/// `guid` as the registry writes it: `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
pub fn braced(guid: &GUID) -> String {
    let [a, b, c, d, e, f, g, h] = guid.data4;
    format!(
        "{{{:08X}-{:04X}-{:04X}-{a:02X}{b:02X}-{c:02X}{d:02X}{e:02X}{f:02X}{g:02X}{h:02X}}}",
        guid.data1, guid.data2, guid.data3
    )
}

/// One notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    /// Names it: a later notification with the same tag replaces this one, and a click on it
    /// comes back with it.
    pub tag: String,
    pub title: String,
    pub body: String,
}

type Handler = Arc<dyn Fn() + Send + Sync>;

/// Shows notifications as one app, and hands their clicks back.
pub struct Toasts {
    /// The thread's queue; `None` if it couldn't start.
    requests: Option<Sender<Request>>,
}

struct Request {
    toast: Toast,
    on_click: Handler,
}

impl Toasts {
    /// Starts the notification thread for `app_id`, which registers the click activator. A build
    /// without the installer's Start menu shortcut (a dev build) passes `shown_as`, the name and
    /// the image file the notifications show. A click on a notification this run didn't show,
    /// or no longer remembers, calls `on_other`.
    pub fn start(
        app_id: impl Into<String>,
        shown_as: Option<(String, PathBuf)>,
        on_other: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let app_id = app_id.into();
        let clicks = Arc::new(Clicks {
            recent: Mutex::default(),
            other: Box::new(on_other),
        });
        let (sender, requests) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("toasts".into())
            .spawn(move || serve(&app_id, shown_as.as_ref(), &clicks, &requests))
            .inspect_err(|error| tracing::error!(%error, "can't start the toast thread"));
        Self {
            requests: started.ok().map(|_| sender),
        }
    }

    /// Shows `toast`; a click on it calls `on_click`, on a thread of COM's. Returns at once: the
    /// toast thread does the rest, and logs what fails.
    pub fn show(&self, toast: Toast, on_click: impl Fn() + Send + Sync + 'static) {
        let Some(requests) = &self.requests else {
            return;
        };
        let request = Request {
            toast,
            on_click: Arc::new(on_click),
        };
        if requests.send(request).is_err() {
            tracing::error!("the toast thread is gone; no notification");
        }
    }
}

/// The click handlers of the last notifications shown, by tag.
struct Clicks {
    recent: Mutex<VecDeque<(String, Handler)>>,
    other: Box<dyn Fn() + Send + Sync>,
}

impl Clicks {
    fn recent(&self) -> MutexGuard<'_, VecDeque<(String, Handler)>> {
        self.recent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remembers `on_click` for `tag`, in place of an earlier one with that tag.
    fn keep(&self, tag: String, on_click: Handler) {
        let mut recent = self.recent();
        recent.retain(|(kept, _)| *kept != tag);
        if recent.len() == KEPT {
            recent.pop_front();
        }
        recent.push_back((tag, on_click));
    }

    /// The notification `tag` was clicked.
    fn click(&self, tag: &str) {
        let known = self
            .recent()
            .iter()
            .find(|(kept, _)| kept == tag)
            .map(|(_, on_click)| Arc::clone(on_click));
        // A panic must not cross back into COM.
        let _ = run_job("notification click", || {
            match known {
                Some(on_click) => on_click(),
                None => (self.other)(),
            }
            Ok(())
        });
    }
}

/// The toast thread: joins the MTA, registers the activator, then shows each request.
fn serve(
    app_id: &str,
    shown_as: Option<&(String, PathBuf)>,
    clicks: &Arc<Clicks>,
    requests: &Receiver<Request>,
) {
    // SAFETY: a thread of our own that hasn't touched COM; it stays in the MTA until it ends.
    if let Err(error) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
        tracing::error!(%error, "the toast thread can't join the MTA; no notifications");
        return;
    }
    let class = activator(app_id);
    if let Err(error) = register(app_id, &class, shown_as) {
        tracing::warn!(code = ?error.code, "can't register Jerry for notification clicks");
    }
    let factory: IClassFactory = Factory {
        clicks: Arc::clone(clicks),
    }
    .into();
    let context = CLSCTX_LOCAL_SERVER;
    // SAFETY: a valid class id and factory. The registration lasts as long as the process: this
    // thread, and with it Jerry's MTA, stays until Jerry ends.
    let registered =
        unsafe { CoRegisterClassObject(&class, &factory, context, REGCLS_MULTIPLEUSE) };
    if let Err(error) = registered {
        tracing::warn!(%error, "can't take notification clicks");
    }
    let notifier = match ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))
    {
        Ok(notifier) => notifier,
        Err(error) => {
            tracing::error!(%error, "no toast notifier; no notifications");
            return;
        }
    };
    // Shown notifications stay referenced for a while, so `Failed` can still report.
    let mut alive = VecDeque::with_capacity(KEPT);
    for request in requests {
        let tag = request.toast.tag.clone();
        match run_job("show a notification", || {
            Ok(show(&notifier, &request.toast)?)
        }) {
            Ok(notification) => {
                clicks.keep(tag, request.on_click);
                if alive.len() == KEPT {
                    alive.pop_front();
                }
                alive.push_back(notification);
            }
            Err(error) => tracing::warn!(code = ?error.code, "can't show a notification"),
        }
    }
}

fn show(notifier: &ToastNotifier, toast: &Toast) -> windows::core::Result<ToastNotification> {
    let notification = ToastNotification::CreateToastNotification(&content(toast)?)?;
    notification.SetTag(&HSTRING::from(&toast.tag))?;
    notification.SetGroup(&HSTRING::from(GROUP))?;
    notification.Failed(&TypedEventHandler::new(
        |_: Ref<ToastNotification>, failed: Ref<ToastFailedEventArgs>| {
            if let Some(failed) = failed.as_ref() {
                let code = failed.ErrorCode().map(|code| code.0).unwrap_or_default();
                tracing::warn!(
                    code = format!("{code:#010x}"),
                    "Windows didn't show a notification"
                );
            }
            Ok(())
        },
    ))?;
    notifier.Show(&notification)?;
    Ok(notification)
}

/// The notification's XML: [`TEMPLATE`] with `toast`'s tag as its `launch` and its title and body
/// as the text of its two `<text>` elements, so a name with `&` or `<` stays text.
fn content(toast: &Toast) -> windows::core::Result<XmlDocument> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(TEMPLATE))?;
    xml.DocumentElement()?
        .SetAttribute(&HSTRING::from("launch"), &HSTRING::from(&toast.tag))?;
    let texts = xml.GetElementsByTagName(&HSTRING::from("text"))?;
    texts.Item(0)?.SetInnerText(&HSTRING::from(&toast.title))?;
    texts.Item(1)?.SetInnerText(&HSTRING::from(&toast.body))?;
    Ok(xml)
}

/// Makes `class` the activator for `app_id`'s notifications, with this `jerry.exe` as its
/// server, and, for a build without a Start menu shortcut, gives the AUMID its name and icon.
/// Written on every start, so the path follows Jerry wherever it is.
fn register(
    app_id: &str,
    class: &GUID,
    shown_as: Option<&(String, PathBuf)>,
) -> Result<(), JerryError> {
    let class = braced(class);
    let exe = std::env::current_exe()?;
    let server: Vec<u16> = ["\"".as_ref(), exe.as_os_str(), "\"".as_ref()]
        .into_iter()
        .flat_map(std::ffi::OsStr::encode_wide)
        .collect();
    let key = Key::create(&format!(r"Software\Classes\CLSID\{class}\LocalServer32"))?;
    key.set(PCWSTR::null(), &server)?;
    let key = Key::create(&format!(r"Software\Classes\AppUserModelId\{app_id}"))?;
    key.set(
        w!("CustomActivator"),
        &class.encode_utf16().collect::<Vec<_>>(),
    )?;
    if let Some((name, icon)) = shown_as {
        key.set(w!("DisplayName"), &name.encode_utf16().collect::<Vec<_>>())?;
        key.set(
            w!("IconUri"),
            &icon.as_os_str().encode_wide().collect::<Vec<_>>(),
        )?;
    }
    Ok(())
}

/// An open registry key under HKCU, closed when dropped.
struct Key(HKEY);

impl Key {
    /// Opens `path` under HKCU for writing, created if missing.
    fn create(path: &str) -> Result<Self, JerryError> {
        let mut key = HKEY::default();
        // SAFETY: a valid, NUL-terminated path that outlives the call; `key` receives the handle,
        // closed on drop.
        unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &raw mut key,
                None,
            )
        }
        .ok()?;
        Ok(Self(key))
    }

    /// Writes `value` (UTF-16, no NUL) as the string value `name`; a null name is the key's
    /// default value.
    fn set(&self, name: PCWSTR, value: &[u16]) -> Result<(), JerryError> {
        let bytes: Vec<u8> = value
            .iter()
            .chain([&0])
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        // SAFETY: an open key, a NUL-terminated name or null, and a NUL-terminated UTF-16 string,
        // its length counting the NUL, as REG_SZ wants.
        unsafe { RegSetValueExW(self.0, name, None, REG_SZ, Some(&bytes)) }.ok()?;
        Ok(())
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle `create` opened, closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Makes the activator for COM: Windows asks for one per click.
#[implement(IClassFactory)]
struct Factory {
    clicks: Arc<Clicks>,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        if object.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: COM's caller hands a writable slot for the result.
        unsafe { *object = std::ptr::null_mut() };
        if outer.as_ref().is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let activator: IUnknown = Activator {
            clicks: Arc::clone(&self.clicks),
        }
        .into();
        // SAFETY: `iid` and `object` are the interface id and result slot COM's caller passed.
        unsafe { activator.query(iid, object) }.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

/// What Windows calls when a notification is clicked.
#[implement(INotificationActivationCallback)]
struct Activator {
    clicks: Arc<Clicks>,
}

impl INotificationActivationCallback_Impl for Activator_Impl {
    fn Activate(
        &self,
        _app_id: &PCWSTR,
        arguments: &PCWSTR,
        _data: *const NOTIFICATION_USER_INPUT_DATA,
        _count: u32,
    ) -> windows::core::Result<()> {
        let tag = if arguments.is_null() {
            String::new()
        } else {
            // SAFETY: COM passes a NUL-terminated string that lives through the call.
            unsafe { arguments.to_string() }.unwrap_or_default()
        };
        tracing::info!(tag, "a notification was clicked");
        self.clicks.click(&tag);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn a_title_and_body_stay_text_in_the_xml() {
        let toast = Toast {
            tag: "transfer-1-2".into(),
            title: "Copy finished".into(),
            body: "3 files copied to R&D <ნახაზები>".into(),
        };
        let xml = content(&toast).expect("xml").GetXml().expect("text");
        assert_eq!(
            xml.to_string(),
            "<toast launch=\"transfer-1-2\"><visual><binding template=\"ToastGeneric\">\
             <text>Copy finished</text><text>3 files copied to R&amp;D &lt;ნახაზები&gt;</text>\
             </binding></visual></toast>"
        );
    }

    #[test]
    fn a_test_process_has_no_window_in_front() {
        assert!(!in_front());
    }

    #[test]
    fn each_app_id_has_its_own_activator_on_every_start() {
        let installed = activator("io.github.tshamugia.jerry");
        assert_eq!(installed, activator("io.github.tshamugia.jerry"));
        assert_ne!(
            installed,
            activator("io.github.tshamugia.jerry.dev4d313c75")
        );
        let text = braced(&installed);
        assert_eq!(text.len(), 38);
        assert!(text.starts_with("{4A657272-7954-6F61-"), "{text}");
    }

    #[test]
    fn a_click_reaches_its_own_notification_or_else_the_fallback() {
        let own = Arc::new(AtomicUsize::new(0));
        let other = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&other);
        let clicks = Clicks {
            recent: Mutex::default(),
            other: Box::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            }),
        };
        let counted = Arc::clone(&own);
        clicks.keep(
            "transfer-1-1".into(),
            Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            }),
        );
        clicks.click("transfer-1-1");
        clicks.click("transfer-9-1");
        clicks.click("");
        assert_eq!(own.load(Ordering::SeqCst), 1);
        assert_eq!(other.load(Ordering::SeqCst), 2);
        for n in 2..=KEPT + 1 {
            clicks.keep(format!("transfer-1-{n}"), Arc::new(|| {}));
        }
        clicks.click("transfer-1-1");
        assert_eq!(own.load(Ordering::SeqCst), 1, "forgotten after {KEPT} more");
        assert_eq!(clicks.recent().len(), KEPT);
    }
}
