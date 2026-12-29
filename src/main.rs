#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::all, clippy::pedantic)]
#![allow(clippy::cast_precision_loss)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use tracing_subscriber::EnvFilter;

use apparea::app::{LaunchOptions, run_app};
use apparea::cache::icon_pack::{DecodedIcon, IconPackCache};
use apparea::config::settings::VitaSettings;
use apparea::config::themes::ThemeRegistry;
use apparea::engine::layout::Size2;
use apparea::engine::physics::VitaPhysicsEngine;
use apparea::platform::{IpcCommand, create_backend, try_send_ipc_command};
use apparea::renderer::exporter::HeadlessExporter;

#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)]
struct CliArgs {
    mock_apps: bool,
    toggle: bool,
    background: bool,
    settings: bool,
    dump_frame: Option<PathBuf>,
    dump_turntable: Option<PathBuf>,
    export_demo: Option<PathBuf>,
    export_folders: Option<PathBuf>,
    benchmark_cache: bool,
    theme: Option<String>,
    help: bool,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut cli = CliArgs::default();
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--mock-apps" => cli.mock_apps = true,
            "--toggle" => cli.toggle = true,
            "--background" => cli.background = true,
            "--settings" => cli.settings = true,
            "--benchmark-cache" => cli.benchmark_cache = true,
            "-h" | "--help" => cli.help = true,
            "--theme" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--theme requires a theme id or name".to_owned())?;
                cli.theme = Some(val);
            }
            "--dump-frame" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--dump-frame requires an output PNG path".to_owned())?;
                cli.dump_frame = Some(PathBuf::from(val));
            }
            "--dump-turntable" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--dump-turntable requires an output directory".to_owned())?;
                cli.dump_turntable = Some(PathBuf::from(val));
            }
            "--export-demo" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--export-demo requires an output directory".to_owned())?;
                cli.export_demo = Some(PathBuf::from(val));
            }
            "--export-folders" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--export-folders requires an output directory".to_owned())?;
                cli.export_folders = Some(PathBuf::from(val));
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(cli)
}

fn print_help() {
    println!(
        "AppArea — Cross-Platform PS Vita LiveArea 3D Launcher\n\
         \n\
         USAGE:\n\
         \tapparea [OPTIONS]\n\
         \n\
         OPTIONS:\n\
         \t--toggle                 Toggle running daemon (< 5ms IPC) or launch & present\n\
         \t--background             Start silently in the background without opening the grid\n\
         \t--settings               Open Settings standalone (or forward to active daemon)\n\
         \t--mock-apps              Use deterministic 48-app mock backend (headless/CI safe)\n\
         \t--theme <ID>             Override silk wave theme (e.g. classic_blue, sakura_pink, cosmic_gold)\n\
         \t--dump-frame <PNG>       Render a headless offscreen 1280x720 PNG snapshot and exit\n\
         \t--dump-turntable <DIR>   Export 5-angle 3D glass coin turntable PNGs and exit\n\
         \t--export-demo <DIR>      Export curated feature showcase PNGs and exit\n\
         \t--export-folders <DIR>   Export PS Vita folder & Edit Mode showcase PNGs and exit\n\
         \t--benchmark-cache        Benchmark Zstd generation-packed mmap Page-0 icon cache\n\
         \t-h, --help               Print this help message"
    );
}

fn run_cache_benchmark(use_mock: bool) -> Result<(), String> {
    let mut backend = create_backend(use_mock);
    let mut apps = backend.scan_applications();
    if !use_mock && apps.is_empty() {
        backend = create_backend(true);
        apps = backend.scan_applications();
    }
    let page0_count = apps.len().min(22);

    let temp_dir = std::env::temp_dir().join(format!("apparea-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    let cache = IconPackCache::open(&temp_dir);

    let items: Vec<_> = apps[..page0_count]
        .iter()
        .map(|app| {
            DecodedIcon::from_raw(app, backend.extract_icon_rgba8(app), true)
                .into_write_item(app, true)
        })
        .collect();

    let t_encode = Instant::now();
    cache
        .put_batch(&items)
        .map_err(|e| format!("put_batch failed: {e}"))?;
    let encode_ms = t_encode.elapsed().as_secs_f64() * 1000.0;

    let requests: Vec<_> = apps[..page0_count]
        .iter()
        .map(|a| (a.id.as_str(), a.exec_path.as_str(), a.mtime_ns))
        .collect();

    // Warm thread-local Zstd decompressors once, then time steady-state parallel Page-0 decode
    let _ = cache.get_batch_parallel(&requests, true);
    let t_decode = Instant::now();
    let decoded = cache.get_batch_parallel(&requests, true);
    let decode_ms = t_decode.elapsed().as_secs_f64() * 1000.0;

    let pack_bytes = std::fs::metadata(temp_dir.join("icons_gen_1.pack")).map_or(0, |m| m.len());
    let raw_bytes = page0_count * 256 * 256 * 4;

    println!(
        "CACHE_BENCHMARK icons={} raw_kb={:.1} zstd_pack_kb={:.1} ratio={:.2}x encode_ms={:.2} parallel_decode_ms={:.2}",
        decoded.len(),
        raw_bytes as f64 / 1024.0,
        pack_bytes as f64 / 1024.0,
        raw_bytes as f64 / pack_bytes.max(1) as f64,
        encode_ms,
        decode_ms
    );

    let _ = std::fs::remove_dir_all(&temp_dir);
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn main() -> ExitCode {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();

    let cli = match parse_args() {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("error: {msg}");
            print_help();
            return ExitCode::from(2);
        }
    };

    if cli.help {
        print_help();
        return ExitCode::SUCCESS;
    }

    if cli.benchmark_cache {
        return match run_cache_benchmark(cli.mock_apps) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("benchmark failed: {e}");
                ExitCode::FAILURE
            }
        };
    }

    // Headless GPU export CLI modes (never touch live daemon IPC)
    if cli.dump_frame.is_some()
        || cli.dump_turntable.is_some()
        || cli.export_demo.is_some()
        || cli.export_folders.is_some()
    {
        let backend = create_backend(cli.mock_apps);
        let mut exporter = match HeadlessExporter::new() {
            Ok(ex) => ex,
            Err(e) => {
                eprintln!("failed to initialize headless GPU exporter: {e}");
                return ExitCode::FAILURE;
            }
        };

        let theme_id = cli.theme.as_deref().unwrap_or("classic_blue");
        if let Some(ref out_png) = cli.dump_frame {
            let apps = backend.scan_applications();
            let settings = VitaSettings {
                wave_theme_id: theme_id.to_owned(),
                ..VitaSettings::default()
            };
            let themes = ThemeRegistry::default();
            exporter.load_icons_from_backend(&backend, &apps, settings.auto_backdrop_fill);

            let mut engine = VitaPhysicsEngine::new();
            engine.set_apps(apps);
            let vp = Size2::new(1280.0, 720.0);
            engine.snap_to_steady_state(0, vp, &settings);
            engine.step(0.016, vp, &settings);

            if let Err(e) =
                exporter.render_to_png(out_png, 1280, 720, 1.0, &engine, &settings, &themes)
            {
                eprintln!("--dump-frame failed: {e}");
                return ExitCode::FAILURE;
            }
            println!("DUMPED_FRAME path={}", out_png.display());
        }

        if let Some(ref dir) = cli.dump_turntable {
            match exporter.export_turntable(dir, &backend, theme_id) {
                Ok(files) => println!(
                    "DUMPED_TURNTABLE count={} dir={}",
                    files.len(),
                    dir.display()
                ),
                Err(e) => {
                    eprintln!("--dump-turntable failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }

        if let Some(ref dir) = cli.export_demo {
            match exporter.export_demo_suite(dir, &backend) {
                Ok(files) => println!("EXPORTED_DEMO count={} dir={}", files.len(), dir.display()),
                Err(e) => {
                    eprintln!("--export-demo failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }

        if let Some(ref dir) = cli.export_folders {
            match exporter.export_folder_showcase(dir, &backend) {
                Ok(files) => {
                    println!(
                        "EXPORTED_FOLDERS count={} dir={}",
                        files.len(),
                        dir.display()
                    );
                }
                Err(e) => {
                    eprintln!("--export-folders failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        return ExitCode::SUCCESS;
    }

    // Single-instance IPC fast-path (< 5ms): forward toggle / settings to running daemon & exit 0
    if cli.settings && try_send_ipc_command(IpcCommand::OpenSettings) {
        return ExitCode::SUCCESS;
    }
    if cli.background && !cli.toggle && try_send_ipc_command(IpcCommand::Ping) {
        return ExitCode::SUCCESS;
    }
    if !cli.settings && try_send_ipc_command(IpcCommand::Toggle) {
        return ExitCode::SUCCESS;
    }

    let options = LaunchOptions {
        use_mock_apps: cli.mock_apps,
        show_immediately: cli
            .toggle
            .then_some(true)
            .or((cli.background || cli.settings).then_some(false)),
        open_settings_immediately: cli.settings,
        theme_override: cli.theme,
    };

    match run_app(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fatal: {e}");
            ExitCode::FAILURE
        }
    }
}
