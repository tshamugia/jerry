//! Jerry's Tauri shell: windows, IPC commands, events and protocols. Thin glue only: file work
//! lives in `jerry-core`, Shell and COM work in `jerry-win`.

pub mod asset;
pub mod clipboard;
pub mod delete;
#[cfg(debug_assertions)]
mod dev;
pub mod drag;
pub mod drives;
pub mod drop;
pub mod favorites;
pub mod history;
pub mod icons;
pub mod instance;
pub mod ipc;
pub mod jobs;
pub mod listing;
pub mod logging;
pub mod navigation;
pub mod preview;
pub mod properties;
pub mod rename;
pub mod results;
pub mod search;
pub mod session;
pub mod shell;
pub mod storage;
pub mod taskbar;
pub mod thumbnails;
pub mod title_bar;
pub mod toast;
pub mod transfers;
pub mod updates;
pub mod views;
pub mod window;

use std::time::{Duration, Instant};

use specta_typescript::{Typescript, semantic};
use tauri::{AppHandle, Manager, RunEvent, State, WebviewWindow, WindowEvent};
use tauri_specta::{Builder, collect_commands, collect_events};

/// Where `pnpm bindings` writes the generated TypeScript.
const BINDINGS_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/ipc/bindings.ts");

/// How long to wait for the UI's `app_ready` before showing the window anyway.
const SHOW_FALLBACK: Duration = Duration::from_secs(5);

/// The bindings' `typedError`: a command's rejection becomes `{ status: "error", error }` only
/// when it is a `JerryError`. Anything else (an unknown command, a bad argument) is a bug and
/// stays thrown, so the error type in the bindings never lies.
///
/// tauri-specta follows it with `_assertTypedErrorFollowsContract`, a constant nothing reads, which
/// fails our `noUnusedLocals`; the trailing `@ts-ignore` covers that next line.
const TYPED_ERROR: &str = r#"async function typedError<T, E>(result: Promise<T>): Promise<{ status: "ok"; data: T } | { status: "error"; error: E }> {
    try {
        return { status: "ok", data: await result };
    } catch (e) {
        if (typeof e === "object" && e !== null && "code" in e) return { status: "error", error: e as E };
        throw e instanceof Error ? e : new Error(String(e));
    }
}

// @ts-ignore: tauri-specta's unused contract check below fails noUnusedLocals."#;

/// The app version, from the workspace `Cargo.toml`.
#[tauri::command]
#[specta::specta]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Called by the UI once its first frame is painted. The window is created hidden and shown
/// only now, so it never flashes white; a `--background` start keeps it hidden until the next
/// start (#43).
#[tauri::command]
#[specta::specta]
fn app_ready(app: AppHandle, window: WebviewWindow, instance: State<'_, instance::Instance>) {
    window::before_show(&app);
    if instance.page_ready(window.label()) {
        show(&window);
    }
}

fn show(window: &WebviewWindow) {
    if let Err(error) = window.show() {
        tracing::error!(%error, "failed to show the window");
    }
}

/// Every command the UI may call; dev builds add the dev panel's (`dev.rs`). The same list
/// feeds the invoke handler and the bindings.
macro_rules! commands {
    ($($dev:tt)*) => {
        collect_commands![
            app_version,
            app_ready,
            instance::app_exit,
            instance::launch_take,
            listing::listing_open,
            listing::listing_sort,
            listing::listing_close,
            navigation::resolve_path,
            navigation::autocomplete_path,
            navigation::folder_subfolders,
            shell::open_entries,
            shell::show_in_explorer,
            shell::listing_show_in_explorer,
            shell::open_terminal,
            shell::folder_copy_path,
            clipboard::clipboard_copy,
            clipboard::clipboard_paste,
            clipboard::clipboard_copy_text,
            clipboard::clipboard_cut_entries,
            clipboard::clipboard_content,
            clipboard::paste_as_file,
            drag::drag_threshold,
            drag::drag_start,
            drop::drop_target_update,
            drop::drop_finish,
            delete::delete_check,
            delete::delete_measure,
            delete::delete_measure_cancel,
            delete::delete_recycle,
            delete::delete_permanently,
            rename::create_folder,
            rename::create_file,
            rename::rename,
            properties::properties_read,
            properties::calculate_size,
            properties::calculate_size_cancel,
            properties::attributes_set,
            search::search_start,
            search::search_cancel,
            search::search_history_list,
            search::search_history_add,
            search::search_history_remove,
            preview::preview_open,
            preview::preview_close,
            preview::preview_properties,
            transfers::transfer_enqueue,
            transfers::transfer_duplicate,
            transfers::transfer_control,
            transfers::transfer_reorder,
            transfers::transfer_retry_failed,
            transfers::transfer_show_failure,
            transfers::transfer_list,
            transfers::conflict_resolve,
            history::undo,
            history::redo,
            history::history_leave,
            history::history_state,
            drives::drives_list,
            drives::folder_space,
            drives::eject_check,
            drives::eject,
            drives::sidebar_places,
            drives::network_places_list,
            drives::network_place_add,
            drives::network_place_remove,
            drives::recycle_bin_open,
            favorites::favorites_list,
            favorites::favorites_add,
            favorites::favorites_rename,
            favorites::favorites_remove,
            favorites::favorites_move,
            favorites::favorites_group_add,
            favorites::favorites_group_rename,
            favorites::favorites_group_remove,
            favorites::favorites_group_move,
            favorites::favorites_check,
            favorites::recent_folders_list,
            storage::settings_get,
            storage::settings_set,
            storage::keybindings_get,
            session::session_restore,
            session::session_save,
            views::folder_view_save,
            title_bar::title_bar_attach,
            title_bar::title_bar_set_buttons,
            title_bar::title_bar_press,
            window::appearance_get,
            updates::update_offer,
            updates::update_install,
            toast::transfer_toast,
            $($dev)*
        ]
    };
}

fn specta_builder() -> Builder<tauri::Wry> {
    #[cfg(debug_assertions)]
    let commands = commands![
        dev::dev_sample_error,
        dev::dev_panic_in_job,
        dev::dev_block_main_thread,
        dev::dev_long_task,
        dev::dev_stream,
        dev::dev_synth_folder,
        dev::dev_icon_stats,
        dev::dev_open_window,
    ];
    #[cfg(not(debug_assertions))]
    let commands = commands![];

    Builder::<tauri::Wry>::new()
        .commands(commands)
        .events(collect_events![
            storage::SettingsChanged,
            clipboard::ClipboardChanged,
            window::AppearanceChanged,
            drives::DrivesChanged,
            drives::NetworkPlacesChanged,
            drop::DragOver,
            drop::DragLeft,
            drop::DragDropped,
            favorites::FavoritesChanged,
            favorites::RecentFoldersChanged,
            instance::LaunchOpened,
            updates::UpdateChanged,
            transfers::TransfersChanged,
            transfers::TransfersProgressed,
            transfers::TransferFinished,
            history::HistoryChanged,
            history::HistoryUndone
        ])
        // One TypeScript type per Rust type. With serde phases a `Channel<T>` argument got T's
        // deserialize shape (`T_Deserialize`), though Rust only ever serializes T.
        .disable_serde_phases()
        // `f64` as `number`, not `number | null`: Jerry never sends NaN or infinity.
        .semantic_types(semantic::Configuration::empty().enable_lossless_floats())
        .typed_error_impl(TYPED_ERROR)
}

/// Writes the IPC types to `src/ipc/bindings.ts` (`pnpm bindings`).
pub fn export_bindings() -> Result<(), specta_typescript::Error> {
    specta_builder().export(Typescript::default(), BINDINGS_PATH)
}

/// What starts before Tauri, in parallel with it and WebView2: the database opens on its own
/// thread (commands wait for it), and the session is read once it is open, with the listings of
/// the folders it shows started (#42).
struct Core {
    db: storage::Db,
    recent: favorites::Recent,
    listings: listing::Listings,
    sessions: session::Sessions,
}

impl Core {
    fn start() -> Self {
        let db = storage::Db::open(storage::db_path());
        let recent = favorites::Recent::new(db.clone());
        let listings = listing::Listings::new({
            let recent = recent.clone();
            move |folder| recent.visit(folder)
        });
        let sessions = session::Sessions::start(db.clone(), listings.clone());
        Self {
            db,
            recent,
            listings,
            sessions,
        }
    }
}

/// Builds and runs the app until it exits. If Jerry runs already, hands this start's arguments
/// to it and exits instead (#43).
pub fn run() -> tauri::Result<()> {
    logging::init();
    let launch = instance::Launch::from_env();
    #[cfg_attr(not(debug_assertions), expect(unused_mut))]
    let mut context = tauri::generate_context!();
    #[cfg(debug_assertions)]
    instance::scope_to_build(&mut context);
    // Another Jerry runs: this start only hands its arguments over, so none of Jerry's own work
    // starts early. Should that Jerry exit meanwhile, `setup` starts it late.
    let handing_off = instance::another_running(&context.config().identifier);
    if handing_off {
        tracing::info!("Jerry runs already; handing this start over");
    }
    // Before any window: the taskbar counts Jerry's windows as its Start menu shortcut's, and
    // Windows' notifications go by the same AUMID (#62).
    if let Err(error) = jerry_win::toast::set_app_id(&context.config().identifier) {
        tracing::error!(%error, "can't give Jerry its AUMID");
    }
    // Before the Shell pool starts: this thread must be the process's main STA, not a pool worker
    // (`enter_sta` says why).
    if let Err(error) = jerry_win::main_thread::enter_sta() {
        tracing::error!(%error, "the main thread couldn't enter its STA");
    }
    let early = (!handing_off).then(Core::start);
    let builder = specta_builder();

    // Keep the bindings fresh while developing; CI checks the committed file. Not from a start
    // that hands over: the dev server would reload the running Jerry's page.
    #[cfg(debug_assertions)]
    if !handing_off && let Err(error) = export_bindings() {
        tracing::error!(%error, "failed to export IPC bindings");
    }

    let app = tauri::Builder::default()
        // First: a second start hands its arguments over and exits right here, in `build`.
        .plugin(instance::plugin())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(instance::Instance::new(&launch))
        .manage(delete::Deleting::default())
        .manage(search::Searches::default())
        .manage(properties::Sizing::default())

        .manage(updates::Updates::default())
        .manage(jerry_win::thumbnails::Thumbnails::new())
        .manage(jerry_win::properties::Properties::new())
        .manage(preview::Previews::default())
        .register_asynchronous_uri_scheme_protocol(icons::SCHEME, icons::protocol)
        .register_asynchronous_uri_scheme_protocol(thumbnails::SCHEME, thumbnails::protocol)
        .register_asynchronous_uri_scheme_protocol(asset::SCHEME, asset::protocol)
        .invoke_handler(builder.invoke_handler())
        .on_window_event(|window, event| match event {
            WindowEvent::Moved(_) | WindowEvent::Resized(_) if window.label() == window::MAIN => {
                if let Some(sessions) = window.try_state::<session::Sessions>() {
                    sessions.placed(window);
                }
            }
            WindowEvent::CloseRequested { api, .. } => instance::close_requested(window, api),
            WindowEvent::Focused(true) => instance::focused(window),
            WindowEvent::Destroyed => {
                instance::destroyed(window);
                window.state::<preview::Previews>().close(window.label());
            }
            _ => {}
        })
        .setup(move |app| {
            builder.mount_events(app);
            tracing::info!(
                version = %app.package_info().version,
                os_build = jerry_win::os_build(),
                "Jerry starting"
            );
            let Core {
                db,
                recent,
                listings,
                sessions,
            } = early.unwrap_or_else(Core::start);
            app.manage(db.clone());
            app.manage(listings);
            app.manage(sessions.clone());
            app.manage(jerry_win::icons::Icons::new());
            if let Err(error) = jerry_win::main_thread::init() {
                tracing::error!(%error, "main thread setup failed: OLE and run_on_main won't work");
            }
            clipboard::watch(app.handle());
            app.manage(drives::Drives::start(app.handle()));
            // Before the queue, which tells them about the jobs from its start (#62).
            app.manage(taskbar::Taskbar::start(app.handle()));
            app.manage(toast::Toasts::new(app.handle()));
            // Before the queue too: jobs that end are written down in it (#56).
            app.manage(history::start(app.handle()));
            app.manage(transfers::Transfers::start(app.handle(), &db));
            app.manage(drop::Drops::start(app.handle()));
            recent.attach(app.handle());

            // The window gets its theme and Mica at creation, so it needs the settings now, and
            // its place from the session (read right after the database opens).
            let waited = Instant::now();
            let settings = db.settings_within(window::SETTINGS_WAIT);
            let placement = sessions
                .placement_within(window::SETTINGS_WAIT.saturating_sub(waited.elapsed()));
            tracing::info!(
                ms = waited.elapsed().as_millis(),
                "appearance settings and place for the main window"
            );
            app.manage(window::Look::start(app.handle()));
            let window = window::create_main(app, &settings.unwrap_or_default())?;
            if let Some(placement) = placement {
                session::place(&window, &placement);
            }
            instance::first_start(app.handle(), launch);
            updates::start(app.handle());

            // If the UI never reports ready (a script error, say), show the window anyway so
            // Jerry isn't left running invisibly.
            std::thread::spawn(move || {
                std::thread::sleep(SHOW_FALLBACK);
                let instance = window.state::<instance::Instance>();
                if instance.shows_unready(window.label()) {
                    tracing::warn!("UI did not report ready; showing the window anyway");
                    show(&window);
                }
            });
            Ok(())
        })
        .build(context)?;

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            tracing::info!("Jerry exiting");
            // The last second's changes to the tabs.
            if let Some(sessions) = app.try_state::<session::Sessions>() {
                sessions.flush();
            }
            // On the main thread, which put Jerry's files on the clipboard.
            clipboard::flush_on_exit();
            logging::flush();
        }
    });
    Ok(())
}
