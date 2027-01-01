//! The daemon answers the whole batch, including missing names.
use skiff_core::protocol::Response;
use skiffd::session::SessionPool;

mod conn;

#[tokio::test]
async fn resolve_programs_returns_paths_and_explicit_misses() {
    let pool = SessionPool::new();
    let mut client = conn::connect(&pool);
    let reply = client.ask(r#"{"id":1,"cmd":"resolve_programs","names":["sh","/bin/sh","/bin","skiff-no-such-tool"]}"#).await;
    let Response::ProgramPaths { paths } = reply else { panic!("{reply:?}") };
    let expected = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("sh"))
        .find(|file| file.is_file())
        .unwrap();
    assert_eq!(paths["sh"].as_deref(), expected.to_str());
    assert_eq!(paths["/bin/sh"].as_deref(), Some("/bin/sh"));
    assert_eq!(paths["/bin"], None);
    assert_eq!(paths["skiff-no-such-tool"], None);
}
