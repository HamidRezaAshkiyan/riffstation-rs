use riffstation_core::audio::engine::OutputMode;
use riffstation_core::cache::AnalysisCache;
use riffstation_core::service::Service;
use riffstation_core::workspace::Workspace;
use riffstation_mcp::server::McpServer;
use riffstation_mcp::tools;
use serde_json::json;

#[test]
fn second_load_track_of_the_same_file_skips_analysis() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("song.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 22_050,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&wav, spec).unwrap();
    for i in 0..(22_050 * 5) {
        let t = i as f32 / 22_050.0;
        let click = if i % 11_025 < 300 { 0.6 } else { 0.0 };
        w.write_sample((((t * 220.0 * std::f32::consts::TAU).sin() * 0.3 + click) * 30_000.0) as i16).unwrap();
    }
    w.finalize().unwrap();

    let data = dir.path().join(".riffstation-data");
    let ws = Workspace::new(dir.path().to_path_buf(), vec![]).unwrap();
    let service = Service::new(data.clone(), OutputMode::Offline, false)
        .with_cache(AnalysisCache::new(&data).unwrap());
    let mut server = McpServer::new(service, ws);
    tools::register_all(&mut server);

    let load = |server: &McpServer| {
        let r = server
            .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"load_track","arguments":{"path":"song.wav"}}}))
            .unwrap();
        assert_ne!(r["result"]["isError"], true, "load failed: {r}");
    };
    load(&server);
    assert_eq!(server.service.analysis_runs(), 1);
    load(&server);
    assert_eq!(server.service.analysis_runs(), 1, "second load_track must skip analysis");
}
