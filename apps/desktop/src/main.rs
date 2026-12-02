mod a11y;
#[cfg(any(windows, target_os = "linux", test))]
mod a11y_accesskit;
#[cfg(target_os = "macos")]
mod a11y_mac;
mod announce;
mod assets;
#[cfg(any(target_os = "macos", test))]
mod audio_dsp;
#[cfg(target_os = "macos")]
mod audio_tap;
#[cfg(any(target_os = "macos", test))]
mod audio_transcode;
#[cfg(target_os = "macos")]
mod av_deinterlace;
mod av_engine;
#[cfg(target_os = "macos")]
mod av_software_video;
mod awake;
mod benchmark;
mod bluray_nav;
mod bluray_overlay;
mod bluray_player;
mod bluray_textst;
#[cfg(target_os = "macos")]
mod capture_mac;
#[cfg(target_os = "macos")]
mod capture_stream;
mod cast;
mod cli;
mod dvd_nav;
mod dvd_player;
mod dvd_spu;
#[cfg(any(target_os = "macos", test))]
mod ffmpeg_rt;
mod global_keys;
#[cfg(target_os = "macos")]
mod gpu_present;
mod i18n;
mod input;
mod library_files;
mod live_text;
mod logs;
mod menus;
#[cfg(any(target_os = "macos", test))]
mod mkv_hls;
mod model;
mod motion;
mod music;
mod native_subtitles;
mod native_video_ui;
mod network;
mod notify;
mod now_playing;
mod playback;
mod playback_actor;
mod player_input;
mod player_prefs;
mod queue;
mod remote_client;
mod remote_discovery;
mod remote_keep;
mod remote_quality;
mod remote_serve;
mod screenshot;
mod scripts;
mod services;
mod shortcuts;
mod shutdown;
mod smoke;
mod source;
mod srt_relay;
mod store;
mod stream_out;
mod streams;
mod subtitles;
mod teletext;
mod theme;
mod thumbnails;
mod ui;
mod updates;
mod video_adjust;
mod video_frame_ui;
mod video_geometry;
mod video_wall;
#[cfg(target_os = "linux")]
mod wayland_video;
mod web_remote;
mod window_ext;
#[cfg(target_os = "windows")]
mod windows_video;
#[cfg(target_os = "linux")]
mod x11_video;

use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions, point, px, size,
};
use menus::Quit;
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "flick=info".into())
    };
    let first = std::env::args_os().nth(1);
    // The window's messages go to stderr and, for reporting problems, to a
    // log file. Command-line runs leave a running Flick's logs alone.
    let command_line = first.as_deref().is_some_and(|s| {
        matches!(
            s.to_str(),
            Some(
                "--help"
                    | "-h"
                    | "--version"
                    | "-V"
                    | "--smoke-test"
                    | "--benchmark"
                    | "--probe-disc-libraries"
            )
        )
    });
    match (!command_line).then(logs::open).flatten() {
        Some(file) => {
            use tracing_subscriber::fmt::writer::MakeWriterExt;
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(std::io::stderr.and(std::sync::Mutex::new(file)))
                .with_env_filter(filter())
                .init()
        }
        None => tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(filter())
            .init(),
    }
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref().is_some_and(|s| s == "--help" || s == "-h") {
        println!(
            "Flick — desktop video player\n\n{}\n\nBenchmark defaults: 300 seconds, 3840x2160, 16 ms ticks; local video, no window.\n\nShortcuts: Space play/pause · arrows seek/volume · F fullscreen · M mute\n           Ctrl/Cmd+O open · Ctrl/Cmd+L subtitles · Ctrl/Cmd+, settings · ? shortcuts\n\nRequires libmpv. See README.md for installation.",
            cli::USAGE
        );
        return Ok(());
    }
    if first
        .as_deref()
        .is_some_and(|s| s == "--version" || s == "-V")
    {
        println!("Flick {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if first.as_deref().is_some_and(|s| s == "--smoke-test") {
        return smoke::run(&PathBuf::from(args.next().ok_or_else(|| {
            anyhow::anyhow!("Supply a video path after --smoke-test")
        })?));
    }
    if first
        .as_deref()
        .is_some_and(|s| s == "--probe-disc-libraries")
    {
        return smoke::probe_disc_libraries();
    }
    if first.as_deref().is_some_and(|s| s == "--benchmark") {
        return benchmark::run(benchmark::Options::parse(args)?);
    }
    let launch = cli::parse(first.into_iter().chain(args))?;
    let media = launch.media_paths();
    // A Flick already running opens them instead, as VLC's one instance.
    if !launch.new_instance && !media.is_empty() && cli::hand_to_running(&media) {
        return Ok(());
    }
    let path = media.first().cloned();
    cli::set_launch(launch);
    let app = Application::new().with_assets(assets::Assets);
    // Finder's Open With and dropping files on the Dock icon arrive here.
    app.on_open_urls(ui::queue_open_urls);
    app.run(move |cx: &mut App| {
        cli::listen_for_launches();
        input::init(cx);
        shutdown::init(cx);
        // ⌘Q on macOS, Ctrl+Q elsewhere. Clean up services off the UI thread
        // before native quit closes the window and saves playback position.
        cx.on_action(|_: &Quit, cx| shutdown::request(cx));
        cx.bind_keys([KeyBinding::new("secondary-q", Quit, None)]);
        // macOS shows Quit in the app menu, where people look for it, beside
        // the player's own menus.
        menus::init(cx);
        // Inter is the fallback interface font; Geist and Geist Mono are the
        // Vercel style's, and Geist Mono is also the fallback for times.
        // GPUI draws a variable font only at its default weight, so the
        // medium, semibold, and bold weights are separate static files.
        if let Err(error) = cx.text_system().add_fonts(
            [
                include_bytes!("../../../packages/brand/fonts/Inter.ttf").as_slice(),
                include_bytes!("../../../packages/brand/fonts/Inter-Medium.ttf"),
                include_bytes!("../../../packages/brand/fonts/Inter-SemiBold.ttf"),
                include_bytes!("../../../packages/brand/fonts/Inter-Bold.ttf"),
                include_bytes!("../../../packages/brand/fonts/Geist.ttf"),
                include_bytes!("../../../packages/brand/fonts/Geist-Medium.ttf"),
                include_bytes!("../../../packages/brand/fonts/Geist-SemiBold.ttf"),
                include_bytes!("../../../packages/brand/fonts/Geist-Bold.ttf"),
                include_bytes!("../../../packages/brand/fonts/GeistMono.ttf"),
            ]
            .into_iter()
            .map(std::borrow::Cow::Borrowed)
            .collect(),
        ) {
            tracing::warn!(%error, "Could not load the bundled fonts");
        }
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                // GPUI 0.2.2's X11 close callback still holds a platform
                // RefCell borrow. Quit on the next event-loop turn instead.
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(10))
                        .await;
                    let _ = cx.update(|cx| {
                        if cx.windows().is_empty() {
                            shutdown::request(cx);
                        }
                    });
                })
                .detach();
            }
        })
        .detach();
        // The language decides the layout direction before any window opens,
        // so the first frame and the traffic lights are already mirrored.
        i18n::init(store::Store::load().data.appearance.language);
        gpui::set_mirrored_layout(i18n::right_to_left());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1100.), px(740.)),
                cx,
            ))),
            window_min_size: Some(size(px(760.), px(500.))),
            // Flick draws its own title bar in the selected platform style.
            // macOS keeps its native traffic lights; Linux uses client-side
            // decorations when the compositor supports them.
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Flick".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(20.), px(20.))),
            }),
            window_decorations: Some(WindowDecorations::Client),
            // macOS opens opaque. The first frame switches the macOS style's
            // library to the blurred sidebar backdrop (`Theme::backdrop`).
            window_background: if cfg!(target_os = "linux") {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            },
            app_id: Some("flick".into()),
            // UI Automation must subclass the HWND before it becomes visible.
            #[cfg(windows)]
            show: false,
            ..Default::default()
        };
        match cx.open_window(options, |window, cx| {
            let root = cx.new(|cx| ui::Flick::new(path, window, cx));
            shutdown::set_root(root.downgrade(), cx);
            menus::set_target(root.downgrade(), window.window_handle(), cx);
            root
        }) {
            Ok(_handle) => {
                #[cfg(windows)]
                let _ = _handle.update(cx, |_, window, _| window.activate_window());
                cx.activate(true);
            }
            Err(error) => {
                tracing::error!(%error, "Could not open the Flick window");
                shutdown::request(cx);
            }
        }
    });
    services::finish_shutdown();
    Ok(())
}
