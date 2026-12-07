use riffstation_core::audio::engine::OutputMode;
use riffstation_core::cache::AnalysisCache;
use riffstation_core::service::Service;
use riffstation_core::workspace::Workspace;
use riffstation_mcp::server::{run_stdio, McpServer};

fn main() {
    let workspace = match Workspace::from_env() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("riffstation-mcp: cannot set up the workspace: {e}");
            std::process::exit(1);
        }
    };
    let mode = if std::env::var("RIFFSTATION_AUDIO").as_deref() == Ok("speakers") {
        OutputMode::Speakers
    } else {
        OutputMode::Offline
    };
    let allow_ai = std::env::var("RIFFSTATION_ALLOW_MODEL_DOWNLOAD").as_deref() == Ok("1");
    let data_dir = match workspace.prepare_data_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("riffstation-mcp: {e}");
            std::process::exit(1);
        }
    };
    let cache = AnalysisCache::new(&data_dir);
    let mut service = Service::new(data_dir, mode, allow_ai);
    match cache {
        Ok(c) => service = service.with_cache(c),
        Err(e) => eprintln!("riffstation-mcp: analysis cache disabled: {e}"),
    }
    eprintln!("riffstation-mcp: ready (workspace {})", workspace.root().display());
    let mut server = McpServer::new(service, workspace);
    riffstation_mcp::tools::register_all(&mut server);
    run_stdio(server);
}
