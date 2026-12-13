use super::*;

#[test]
fn plt_019_pipeline_run_paints_index_progress_in_a_terminal() {
    let temp = TempDir::new("pipeline-progress");
    let root = corpus(&temp);
    let imported = plain(
        &temp,
        &[
            "clairmap",
            "import",
            &root,
            "--recursive",
            "--until",
            "none",
        ],
    );
    assert_eq!(imported.code, 0);
    let (io, painter) = ScriptedIo::default().with_painter();
    let run = clairmap_io(
        &temp,
        &ScriptedConsole::non_interactive(),
        &io,
        &["clairmap", "pipeline", "run", "--segment", "index"],
    );
    assert_eq!(run.code, 0);
    assert!(
        painter
            .texts("refresh")
            .iter()
            .any(|line| line.contains("正在编入索引"))
    );
}

#[test]
fn plt_019_pipeline_run_exits_130_on_interrupt() {
    let temp = TempDir::new("pipeline-interrupt");
    assert_eq!(plain(&temp, &["clairmap", "init"]).code, 0);
    let (io, painter) = ScriptedIo::default()
        .with_interrupt_requested()
        .with_painter();
    let result = clairmap_io(
        &temp,
        &ScriptedConsole::non_interactive(),
        &io,
        &["clairmap", "pipeline", "run", "--json"],
    );
    assert_eq!(result.code, 130);
    assert_eq!(data_of(&result)["interrupted"], true);
    assert_eq!(painter.texts("line").len(), 1);
}
