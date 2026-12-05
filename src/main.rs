//! `exam-practice`: serves the embedded exam player and a folder of JSON question sets.

mod validate;

use std::{
    fs,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    process::{Command as Process, ExitCode},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use clap::{Args, Parser, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::Notify};
use tower_http::services::ServeDir;

const PLAYER: &str = include_str!("../web/index.html");
const SCHEMA: &str = include_str!("../schema/questions.schema.json");

#[derive(Parser)]
#[command(version, about, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
    #[command(flatten)]
    serve: Serve,
}

#[derive(Subcommand)]
enum Cmd {
    /// Check question sets against the schema
    Validate {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Print the question-set JSON schema
    Schema,
}

#[derive(Args)]
struct Serve {
    /// Folder of *.json question sets
    #[arg(default_value = ".")]
    dir: PathBuf,
    /// Serve only this set: no picker, no upload
    #[arg(long, value_name = "FILE")]
    force: Option<PathBuf>,
    /// Port to listen on (0 picks a free one)
    #[arg(long, default_value_t = 8787)]
    port: u16,
    /// Address to listen on
    #[arg(long, default_value = "127.0.0.1")]
    host: IpAddr,
    /// Open the player in the browser
    #[arg(long)]
    open: bool,
    /// Hide the upload drop zone
    #[arg(long)]
    no_upload: bool,
    /// Write results to this file when an exam is finished
    #[arg(long, value_name = "PATH")]
    results: Option<PathBuf>,
    /// Exit after the first results are written
    #[arg(long, requires = "results")]
    once: bool,
}

struct App {
    dir: PathBuf,
    forced: Option<(String, String)>,
    upload: bool,
    results: Option<PathBuf>,
    once: bool,
    done: Notify,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Results {
    set: String,
    exam: ExamRef,
    mode: String,
    timed_out: bool,
    started_at: String,
    finished_at: String,
    score: Score,
    items: Vec<Item>,
}

#[derive(Deserialize, Serialize)]
struct ExamRef {
    code: Option<String>,
    title: String,
}

#[derive(Deserialize, Serialize)]
struct Score {
    correct: u32,
    total: u32,
    percent: u32,
}

#[derive(Deserialize, Serialize)]
struct Item {
    id: String,
    domain: Value,
    correct: bool,
    answer: Vec<String>,
    expected: Vec<String>,
    flagged: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let outcome = match cli.command {
        Some(Cmd::Schema) => {
            print!("{SCHEMA}");
            Ok(())
        }
        Some(Cmd::Validate { files }) => check(&files),
        None => serve(cli.serve),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Reads a set and validates it, returning its text and parsed form.
fn load(path: &Path) -> Result<(String, Value), String> {
    let name = path.display();
    let raw = fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
    let set: Value =
        serde_json::from_str(&raw).map_err(|e| format!("{name}: invalid JSON: {e}"))?;
    let errors = validate::validate(&set);
    if errors.is_empty() {
        Ok((raw, set))
    } else {
        Err(format!("{name}:\n  {}", errors.join("\n  ")))
    }
}

fn check(files: &[PathBuf]) -> Result<(), String> {
    let mut bad = 0;
    for file in files {
        match load(file) {
            Ok((_, set)) => {
                let n = set["questions"].as_array().map_or(0, Vec::len);
                println!("{}: ok ({n} questions)", file.display());
            }
            Err(message) => {
                eprintln!("{message}");
                bad += 1;
            }
        }
    }
    if bad == 0 {
        Ok(())
    } else {
        Err(format!("{bad} invalid file(s)"))
    }
}

fn serve(args: Serve) -> Result<(), String> {
    let forced = match &args.force {
        Some(path) => {
            let (raw, _) = load(path)?;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Some((name.into_owned(), raw))
        }
        None => {
            if !args.dir.is_dir() {
                return Err(format!("{} is not a folder", args.dir.display()));
            }
            None
        }
    };
    let app = Arc::new(App {
        dir: args.dir,
        upload: !args.no_upload && forced.is_none(),
        forced,
        results: args.results,
        once: args.once,
        done: Notify::new(),
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(run(app, args.host, args.port, args.open))
}

fn router(app: Arc<App>) -> Router {
    let mut router = Router::new()
        .route("/", get(|| async { Html(PLAYER) }))
        .route(
            "/schema.json",
            get(|| async { ([(header::CONTENT_TYPE, "application/schema+json")], SCHEMA) }),
        )
        .route("/api/config", get(config))
        .route("/api/sets", get(sets))
        .route("/api/forced", get(forced))
        .route("/api/results", post(results));
    // A forced set is the only one on offer, so the folder stays private.
    if app.forced.is_none() {
        let files = Router::new()
            .fallback_service(ServeDir::new(&app.dir))
            .layer(middleware::from_fn(json_only));
        router = router.nest("/sets", files);
    }
    router
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .with_state(app)
}

async fn run(app: Arc<App>, host: IpAddr, port: u16, open: bool) -> Result<(), String> {
    let listener = TcpListener::bind((host, port))
        .await
        .map_err(|e| format!("cannot listen on {host}:{port}: {e}"))?;
    let mut addr = listener.local_addr().map_err(|e| e.to_string())?;
    if addr.ip().is_unspecified() {
        addr.set_ip(IpAddr::from([127, 0, 0, 1]));
    }
    let url = format!("http://{addr}/");
    println!("{url}");
    std::io::stdout().flush().ok();
    if open {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(windows) {
            "explorer"
        } else {
            "xdg-open"
        };
        if let Err(e) = Process::new(opener).arg(&url).spawn() {
            eprintln!("could not open a browser ({opener}: {e}); open the URL yourself");
        }
    }

    let stop = Arc::new(Notify::new());
    let server = axum::serve(listener, router(app.clone())).with_graceful_shutdown({
        let stop = stop.clone();
        async move { stop.notified().await }
    });
    let deadline = async {
        tokio::select! {
            _ = app.done.notified() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        stop.notify_one();
        // Browsers keep spare connections open; don't wait on them for long.
        tokio::time::sleep(Duration::from_secs(2)).await;
    };
    tokio::select! {
        served = server => served.map_err(|e| e.to_string()),
        _ = deadline => Ok(()),
    }
}

async fn json_only(request: Request, next: Next) -> Response {
    if request.uri().path().ends_with(".json") {
        next.run(request).await
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn config(State(app): State<Arc<App>>) -> Json<Value> {
    Json(json!({
        "forced": app.forced.as_ref().map(|(name, _)| name),
        "upload": app.upload,
        "results": app.results.is_some(),
        "once": app.once,
    }))
}

/// Lists the valid sets in the folder; re-read on every call so edits show up on reload.
async fn sets(State(app): State<Arc<App>>) -> Json<Vec<Value>> {
    if app.forced.is_some() {
        return Json(Vec::new());
    }
    let mut paths: Vec<PathBuf> = match fs::read_dir(&app.dir) {
        Ok(entries) => entries.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(e) => {
            eprintln!("{}: {e}", app.dir.display());
            Vec::new()
        }
    };
    paths.sort();
    let listed = paths.iter().filter_map(|path| {
        let name = path.file_name()?.to_str()?;
        if !name.ends_with(".json") || name.ends_with(".schema.json") || !path.is_file() {
            return None;
        }
        match load(path) {
            Ok((_, set)) => Some(json!({
                "name": name,
                "title": set["exam"]["title"],
                "code": set["exam"]["code"],
                "questions": set["questions"].as_array().map_or(0, Vec::len),
            })),
            Err(message) => {
                eprintln!("skipping {message}");
                None
            }
        }
    });
    Json(listed.collect())
}

async fn forced(State(app): State<Arc<App>>) -> Response {
    match &app.forced {
        Some((_, raw)) => {
            ([(header::CONTENT_TYPE, "application/json")], raw.clone()).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

// The `Json` extractor insists on a JSON content type, so other web pages can't post here
// without a CORS preflight, which this server never approves.
async fn results(State(app): State<Arc<App>>, Json(body): Json<Results>) -> Response {
    let Some(path) = &app.results else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if let Err(e) = write_atomic(path, &body) {
        eprintln!("cannot write {}: {e}", path.display());
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let s = &body.score;
    eprintln!(
        "results: {}/{} ({}%) written to {}",
        s.correct,
        s.total,
        s.percent,
        path.display()
    );
    if app.once {
        app.done.notify_one();
    }
    StatusCode::NO_CONTENT.into_response()
}

fn write_atomic(path: &Path, body: &Results) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(body)?)?;
    fs::rename(&tmp, path)
}
