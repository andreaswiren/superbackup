//! The interface, exercised against a fake daemon.
//!
//! `crates/app` has no library target, so an integration test cannot `use`
//! the binary's modules. The GUI tree is therefore included by path, together
//! with the two items from `crate::cli` that its entry point names. That is
//! not a trick to route around the module system: it is what lets the whole
//! interface be compiled and driven without the tray, the CLI or the daemon —
//! exactly the isolation the workstream split asks for.

#![allow(dead_code)]

/// The slice of `crate::cli` that `gui::open_or_focus` names.
mod cli {
    pub mod exit {
        pub const OK: i32 = 0;
        pub const FAILED: i32 = 1;
        pub const USAGE: i32 = 2;
        pub const DAEMON_UNREACHABLE: i32 = 3;
    }

    /// Mirrors `cli::args::GlobalArgs` in the fields the window reads.
    #[derive(Debug, Clone, Default)]
    pub struct GlobalArgs {
        pub json: bool,
        pub quiet: bool,
        pub verbose: u8,
        pub no_input: bool,
        pub home: Option<std::path::PathBuf>,
        pub service: bool,
        pub timeout: u64,
    }

    /// Mirrors `cli::args::GuiArgs`: where the tray asks the window to open.
    #[derive(Debug, Clone, Default)]
    pub struct GuiArgs {
        pub screen: Option<String>,
        pub job: Option<String>,
    }
}

/// The real `crate::build`, not a stub.
///
/// The status strip names it, and it is nothing but constants from the build
/// script's environment — which is set for every target in this package, test
/// binaries included. Including it by path costs nothing and cannot drift from
/// what the window actually shows, unlike the hand-written `cli` stub above,
/// which exists only because `crate::cli` is far too large to compile here.
#[path = "../src/build.rs"]
mod build;

#[path = "../src/gui/mod.rs"]
mod gui;

use std::sync::Arc;

use superbackup_core::ipc::testing::MockHandler;

use gui::app::App;
use gui::daemon::MockDaemon;
use gui::fixtures;

/// One frame of the whole interface, laid out at the given size, against a
/// fake daemon. Returns nothing: the assertion is that it did not panic.
fn frame(app: &mut App, ctx: &egui::Context, size: egui::Vec2) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.frame(ctx));
}

fn seeded_app() -> (App, egui::Context, Arc<MockHandler>) {
    let handler = Arc::new(MockHandler::new());
    let ctx = egui::Context::default();
    let mut app = App::new_with_daemon(&ctx, Arc::new(MockDaemon::new(handler.clone())));
    fixtures::seed(&mut app.data);
    // Keep the fixture machine on screen: without this the mock's own empty
    // replies would land on the first frame and replace it.
    app.preview_mode();
    (app, ctx, handler)
}

#[test]
fn every_screen_renders_without_panicking() {
    let (mut app, ctx, _handler) = seeded_app();
    for route in gui::nav::Route::every() {
        app.go(route.clone());
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    }
}

#[test]
fn every_screen_renders_at_the_minimum_window_size() {
    let (mut app, ctx, _handler) = seeded_app();
    for route in gui::nav::Route::every() {
        app.go(route.clone());
        frame(&mut app, &ctx, egui::vec2(900.0, 600.0));
        frame(&mut app, &ctx, egui::vec2(900.0, 600.0));
    }
}

#[test]
fn every_screen_renders_with_a_locked_vault() {
    let (mut app, ctx, _handler) = seeded_app();
    if let Some(s) = &mut app.data.snapshot {
        s.unlocked = false;
        s.health = superbackup_core::state::Health::Attention;
    }
    for route in gui::nav::Route::every() {
        app.go(route.clone());
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    }
}

#[test]
fn every_screen_renders_with_nothing_configured() {
    let handler = Arc::new(MockHandler::new());
    let ctx = egui::Context::default();
    let mut app = App::new_with_daemon(&ctx, Arc::new(MockDaemon::new(handler)));
    app.data.loading = false;
    app.data.link_up = true;
    for route in gui::nav::Route::every() {
        app.go(route.clone());
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    }
}

#[test]
fn every_screen_renders_in_both_themes() {
    for theme in [superbackup_core::model::Theme::Light, superbackup_core::model::Theme::Dark] {
        let (mut app, ctx, _handler) = seeded_app();
        app.data.settings.theme = theme;
        for route in gui::nav::Route::every() {
            app.go(route.clone());
            frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
        }
    }
}

#[test]
fn the_window_survives_a_daemon_that_refuses_everything() {
    let handler = Arc::new(MockHandler::new());
    handler.fail_with(Some(superbackup_core::error::ErrorCode::DaemonUnreachable));
    let ctx = egui::Context::default();
    let mut app = App::new_with_daemon(&ctx, Arc::new(MockDaemon::new(handler)));
    app.data.link_up = false;
    app.data.loading = false;
    for route in gui::nav::Route::every() {
        app.go(route.clone());
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    }
}

#[test]
fn the_window_survives_a_malformed_reply() {
    // A destination that names a provider which does not exist, a run whose
    // job was deleted, and a snapshot with no matching destination: three
    // shapes a daemon should never send and the interface must still render.
    let (mut app, ctx, _handler) = seeded_app();
    fixtures::corrupt(&mut app.data);
    for route in gui::nav::Route::every() {
        app.go(route.clone());
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    }
}

#[test]
fn onboarding_renders_every_step() {
    let handler = Arc::new(MockHandler::new());
    let ctx = egui::Context::default();
    let mut app = App::new_with_daemon(&ctx, Arc::new(MockDaemon::new(handler)));
    app.begin_onboarding();
    for step in gui::validation::OnboardingStep::ALL {
        app.onboarding_goto(step);
        frame(&mut app, &ctx, egui::vec2(880.0, 640.0));
    }
}

#[test]
fn every_modal_renders() {
    let (mut app, ctx, _handler) = seeded_app();
    for modal in gui::modals::Modal::every(&app.data) {
        app.open_modal(modal);
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
        app.close_modal();
    }
}

#[test]
fn an_idle_window_asks_for_no_repaints() {
    let (mut app, ctx, _handler) = seeded_app();
    app.go(gui::nav::Route::Dashboard);
    if let Some(s) = &mut app.data.snapshot {
        s.active_runs.clear();
    }
    app.toasts.clear();
    frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 720.0),
            )),
            ..Default::default()
        },
        |ctx| app.frame(ctx),
    );
    assert!(
        output.viewport_output.values().all(|v| v.repaint_delay
            >= std::time::Duration::from_secs(1)),
        "an idle window must not schedule a repaint: a laptop should not lose an hour of battery to it"
    );
}

#[test]
fn a_running_job_asks_for_repaints() {
    let (mut app, ctx, _handler) = seeded_app();
    app.go(gui::nav::Route::Dashboard);
    frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 720.0),
            )),
            ..Default::default()
        },
        |ctx| app.frame(ctx),
    );
    assert!(
        output
            .viewport_output
            .values()
            .any(|v| v.repaint_delay < std::time::Duration::from_millis(500)),
        "a running job must keep its progress bar moving"
    );
}

#[test]
fn the_first_frame_asks_the_daemon_for_what_it_needs() {
    let handler = Arc::new(MockHandler::new());
    let ctx = egui::Context::default();
    let mut app = App::new_with_daemon(&ctx, Arc::new(MockDaemon::new(handler.clone())));
    frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));

    // Wait for all of them, not just the first.
    //
    // The five go out together on a two-worker runtime and arrive in whatever
    // order they arrive in. Waiting only for `status` and then asserting the
    // other four is a race that a fast machine wins every time and a loaded CI
    // runner does not — which is exactly what it did on Linux.
    const WANTED: [&str; 5] = ["status", "settings.get", "job.list", "dest.list", "provider.list"];
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline
        && WANTED.iter().any(|command| handler.calls(command) == 0)
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    }
    for command in WANTED {
        assert!(handler.calls(command) > 0, "the window never asked for {command}");
    }
}

#[test]
fn unlocking_from_a_blocked_action_performs_that_action() {
    // The most important detail of the locked-vault flow: the user's intent is
    // not thrown away by the interruption.
    let (mut app, ctx, handler) = seeded_app();
    if let Some(s) = &mut app.data.snapshot {
        s.unlocked = false;
    }
    let job = app.data.jobs[0].clone();
    app.request_run(&job);
    assert!(app.modal_is_unlock(), "a blocked run must offer to unlock");

    // And then the frame draws, and a locked vault is a state of the *window*:
    // the lock screen replaces everything and owns the passphrase field, so
    // the modal is dismissed rather than stacked on top of it. What must not
    // be dismissed with it is the thing the user was trying to do.
    frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    assert!(!app.modal_is_unlock(), "two passphrase fields were on screen at once");
    assert_eq!(handler.calls("job.run"), 0, "nothing may run while locked");

    app.complete_unlock_for_test();
    frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline && handler.calls("job.run") == 0 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    }
    assert_eq!(handler.calls("job.run"), 1, "the pending run must be performed after unlocking");
}

/// Write the screenshots the design review works from.
///
/// Ignored by default because it writes files; run with
/// `cargo test -p superbackup --test gui_app -- --ignored screenshots`.
#[test]
#[ignore = "writes design/screenshots"]
fn screenshots() {
    gui::render::write_gallery(std::path::Path::new("../../design/screenshots"))
        .expect("the gallery could not be written");
}

/// Nothing may be laid out past the window's own edge.
///
/// egui does not clip a child that allocates more than its parent offered, so
/// a column sized to a fixed number rather than to the space available silently
/// slides under the scroll bar. This catches that on every screen at both
/// supported window sizes.
#[test]
fn no_screen_draws_outside_the_window() {
    for size in [egui::vec2(1100.0, 720.0), egui::vec2(900.0, 600.0)] {
        let (mut app, ctx, _handler) = seeded_app();
        for route in gui::nav::Route::every() {
            app.go(route.clone());
            for _ in 0..2 {
                frame(&mut app, &ctx, size);
            }
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ctx| app.frame(ctx),
            );
            let widest = ctx
                .tessellate(output.shapes, 1.0)
                .iter()
                .filter_map(|p| match &p.primitive {
                    egui::epaint::Primitive::Mesh(mesh) => {
                        Some(mesh.vertices.iter().map(|v| v.pos.x).fold(0.0f32, f32::max))
                    }
                    _ => None,
                })
                .fold(0.0f32, f32::max);
            assert!(
                widest <= size.x + 1.0,
                "{route:?} at {size:?} laid out to x={widest:.0}, past the window edge"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The bucket picker and the provider test, as view models
// ---------------------------------------------------------------------------
//
// Driven as data, with no frame laid out. The states are the whole point of the
// feature — a picker that becomes the only way in, or a working key reported as
// broken, are behaviour bugs, not rendering bugs, and they should fail here.

use superbackup_core::ipc::protocol::{BucketInfo, BucketsReply, ObjectInfo, ObjectsReply};

fn buckets_reply(names: &[&str], listed: bool, credentials_ok: bool) -> BucketsReply {
    BucketsReply {
        provider_id: uuid::Uuid::nil(),
        buckets: names
            .iter()
            .map(|n| BucketInfo { name: (*n).to_string(), created_at: None })
            .collect(),
        listed,
        credentials_ok,
        detail: (!listed).then(|| "the key may not list buckets".to_string()),
        latency_ms: Some(10),
    }
}

#[test]
fn a_successful_listing_fills_the_picker() {
    let mut state = gui::screens::destination_editor::State::default();
    let provider = uuid::Uuid::new_v4();
    state.buckets_requested(provider);
    assert_eq!(state.picker(provider), gui::screens::destination_editor::BucketPicker::Loading);
    state.buckets_arrived(provider, &buckets_reply(&["a", "b"], true, true));
    assert_eq!(
        state.picker(provider),
        gui::screens::destination_editor::BucketPicker::Ready(vec!["a".into(), "b".into()])
    );
}

#[test]
fn a_key_that_cannot_list_leaves_the_picker_unavailable_and_never_blocks() {
    // The scoped-key case. The credentials are fine; the list is not
    // available; the destination must still be creatable by typing.
    let mut state = gui::screens::destination_editor::State::default();
    let provider = uuid::Uuid::new_v4();
    state.buckets_arrived(provider, &buckets_reply(&[], false, true));
    let gui::screens::destination_editor::BucketPicker::Unavailable(detail) =
        state.picker(provider)
    else {
        panic!("a refused listing must be `Unavailable`, not `Ready` and not a panic");
    };
    assert!(!detail.is_empty(), "the reason has to reach the user");

    // Typing is untouched by any of this: the field is plain state that the
    // picker never owns.
    state.bucket_input = "typed-by-hand".into();
    assert_eq!(state.bucket_input, "typed-by-hand");
}

#[test]
fn a_listing_for_one_provider_is_not_shown_under_another() {
    let mut state = gui::screens::destination_editor::State::default();
    let storj = uuid::Uuid::new_v4();
    let backblaze = uuid::Uuid::new_v4();
    state.buckets_arrived(storj, &buckets_reply(&["storj-only"], true, true));
    assert_eq!(
        state.picker(backblaze),
        gui::screens::destination_editor::BucketPicker::Idle,
        "switching provider must not show the other account's buckets"
    );
}

#[test]
fn an_empty_account_is_an_answer_not_a_failure() {
    let mut state = gui::screens::destination_editor::State::default();
    let provider = uuid::Uuid::new_v4();
    state.buckets_arrived(provider, &buckets_reply(&[], true, true));
    assert_eq!(
        state.picker(provider),
        gui::screens::destination_editor::BucketPicker::Ready(Vec::new())
    );
}

fn objects_reply(keys: &[&str], listed: bool, holds_repository: bool) -> ObjectsReply {
    ObjectsReply {
        bucket: "b".into(),
        prefix: "p/".into(),
        keys: keys
            .iter()
            .map(|k| ObjectInfo { key: (*k).to_string(), size: 1, last_modified: None })
            .collect(),
        truncated: false,
        holds_repository,
        listed,
        detail: (!listed).then(|| "offline".to_string()),
    }
}

#[test]
fn the_prefix_check_distinguishes_a_repository_from_clutter_from_nothing() {
    use gui::screens::destination_editor::PrefixCheck;
    let provider = uuid::Uuid::new_v4();
    let cases = [
        (objects_reply(&["p/kopia.repository"], true, true), PrefixCheck::Repository),
        (objects_reply(&["p/notes.txt"], true, false), PrefixCheck::Occupied),
        (objects_reply(&[], true, false), PrefixCheck::Empty),
    ];
    for (reply, expected) in cases {
        let mut state = gui::screens::destination_editor::State::default();
        state.objects_arrived(provider, &reply);
        assert_eq!(state.prefix_state(provider), Some(expected));
    }
    let mut state = gui::screens::destination_editor::State::default();
    state.objects_arrived(provider, &objects_reply(&[], false, false));
    assert!(matches!(state.prefix_state(provider), Some(PrefixCheck::Unavailable(_))));
}

#[test]
fn a_scoped_key_is_a_qualified_success_in_the_provider_editor_not_a_failure() {
    use gui::screens::provider_editor::ProbeState;
    let mut state = gui::screens::provider_editor::State::default();
    let provider = uuid::Uuid::new_v4();

    state.probe(provider, &buckets_reply(&["one", "two"], true, true));
    assert!(matches!(state.probe_state(provider), Some(ProbeState::Ok { .. })));

    // Credentials proven, listing refused. This must not render as a failure:
    // telling someone their working key is wrong is the one answer that is
    // actively harmful.
    state.probe(provider, &buckets_reply(&[], false, true));
    assert!(
        matches!(state.probe_state(provider), Some(ProbeState::Qualified { .. })),
        "a refused listing with valid credentials is a qualified success"
    );

    // Credentials not proven at all is a genuine failure.
    state.probe(provider, &buckets_reply(&[], false, false));
    assert!(matches!(state.probe_state(provider), Some(ProbeState::Failed(_))));
}

// ---------------------------------------------------------------------------
// Buttons that do nothing
// ---------------------------------------------------------------------------

/// No button's click may be thrown away.
///
/// # Why this is a source scan rather than a type
///
/// `Button::show` returns a `Response`, and a discarded `Response` is a button
/// that is drawn, is clickable, highlights on hover, and does nothing. There is
/// no visual difference, no warning, and no test that would notice — the
/// screen renders exactly as intended.
///
/// It happened **six times**: Close on the git repository dialog, Close on the
/// cron help and the document viewer, Cancel on the new-key and export
/// dialogs, and — worst — both buttons on the first-run screen shown when
/// kopia is missing, which is the one moment a user has no other way forward.
///
/// `#[must_use]` would not have caught any of them, because `let _ =` is
/// precisely the syntax that suppresses it. So the check is on the text: a
/// click has to be *used* — assigned, tested with `.clicked()`, or returned.
///
/// If a genuinely decorative button is ever needed, this test should be
/// updated deliberately, with the reason written down. That is the point: the
/// six above were not decisions, they were oversights that looked like code.
#[test]
fn no_button_has_its_click_discarded() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui");
    let mut offences = Vec::new();
    visit(&root, &mut |path, text| {
        let lines: Vec<&str> = text.lines().collect();
        for (number, line) in lines.iter().enumerate() {
            let trimmed = line.trim_start();
            // Thrown away outright.
            if trimmed.starts_with("let _ = Button::") || trimmed.starts_with("let _ = widgets::") {
                offences.push(format!("{}:{}: {}", path.display(), number + 1, trimmed));
                continue;
            }
            // Read, then ignored. Two Cancel buttons were written this way,
            // each with a comment claiming the modal's own `close` handled it
            // — which covers the header cross and Escape, and never the
            // button. An empty body is as dead as a discarded one, and reads
            // more convincingly, so it is worth its own check.
            if trimmed.contains(".clicked()") && trimmed.ends_with('{') {
                let empty = lines[number + 1..]
                    .iter()
                    .take_while(|l| !l.trim_start().starts_with('}'))
                    .all(|l| {
                        let b = l.trim_start();
                        b.is_empty() || b.starts_with("//")
                    });
                if empty {
                    offences.push(format!(
                        "{}:{}: click handled by nothing: {}",
                        path.display(),
                        number + 1,
                        trimmed
                    ));
                }
            }
        }
    });
    assert!(
        offences.is_empty(),
        "these draw a control and throw its click away, which renders as a control that does \
         nothing:\n{}",
        offences.join("\n")
    );
}

fn visit(dir: &std::path::Path, f: &mut impl FnMut(&std::path::Path, &str)) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            visit(&path, f);
        } else if path.extension().map(|e| e == "rs").unwrap_or(false) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                f(&path, &text);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The terminal dock
// ---------------------------------------------------------------------------
//
// Every terminal in these tests is a scripted one. A window built by
// `App::new_with_daemon` has not been told where its data directory is, and
// the dock takes that to mean "this is not the application": it starts no
// shell, reads no preferences and writes none. See `gui::terminal`.

mod terminal_dock {
    use super::*;
    use egui::{Event, Key, Modifiers};
    use gui::terminal::layout::Axis;

    const SIZE: egui::Vec2 = egui::vec2(1100.0, 720.0);
    /// What the toolkit reports for the Ctrl key on Windows and Linux.
    const CTRL: Modifiers = Modifiers::COMMAND.plus(Modifiers::CTRL);
    const CTRL_SHIFT: Modifiers = CTRL.plus(Modifiers::SHIFT);

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// One frame with keyboard input in it.
    fn frame_with(
        app: &mut App,
        ctx: &egui::Context,
        modifiers: Modifiers,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            modifiers,
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.frame(ctx))
    }

    /// A window with one terminal open and holding the keyboard.
    fn with_a_terminal() -> (App, egui::Context, Arc<MockHandler>) {
        let (mut app, ctx, handler) = seeded_app();
        app.go(gui::nav::Route::Dashboard);
        app.terminal.new_tab();
        // One frame to open it, and two for the focus to settle: the toolkit
        // lets a widget keep Tab for itself only once it has had the focus
        // for a whole frame.
        for _ in 0..3 {
            frame(&mut app, &ctx, SIZE);
        }
        assert_eq!(app.terminal.tab_count(), 1);
        assert!(app.terminal.captures_keyboard(), "a new terminal did not take the keyboard");
        // What a scripted shell "printed" when it opened is not input.
        let _ = app.terminal.focused_script().expect("a scripted terminal").take_written();
        (app, ctx, handler)
    }

    fn typed(app: &App) -> Vec<u8> {
        app.terminal.focused_script().expect("a scripted terminal").written()
    }

    #[test]
    fn ctrl_backtick_opens_the_dock_and_starts_nothing() {
        let (mut app, ctx, _handler) = seeded_app();
        frame(&mut app, &ctx, SIZE);
        assert!(!app.terminal.is_open());
        frame_with(&mut app, &ctx, CTRL, vec![press(Key::Backtick, CTRL)]);
        assert!(app.terminal.is_open());
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.tab_count(), 0, "opening the dock must not start a shell");
        frame_with(&mut app, &ctx, CTRL, vec![press(Key::Backtick, CTRL)]);
        assert!(!app.terminal.is_open());
    }

    #[test]
    fn ctrl_shift_t_opens_the_dock_with_a_terminal_in_it() {
        let (mut app, ctx, _handler) = seeded_app();
        frame(&mut app, &ctx, SIZE);
        frame_with(&mut app, &ctx, CTRL_SHIFT, vec![press(Key::T, CTRL_SHIFT)]);
        frame(&mut app, &ctx, SIZE);
        assert!(app.terminal.is_open());
        assert_eq!(app.terminal.tab_count(), 1);
        assert!(app.terminal.captures_keyboard());
    }

    #[test]
    fn what_is_typed_reaches_the_shell_including_tab_and_escape() {
        let (mut app, ctx, _handler) = with_a_terminal();
        frame_with(
            &mut app,
            &ctx,
            Modifiers::NONE,
            vec![
                press(Key::L, Modifiers::NONE),
                Event::Text("l".into()),
                press(Key::S, Modifiers::NONE),
                Event::Text("s".into()),
                press(Key::Tab, Modifiers::NONE),
                press(Key::Escape, Modifiers::NONE),
                press(Key::Enter, Modifiers::NONE),
            ],
        );
        assert_eq!(typed(&app), b"ls\t\x1b\r");
        // And the terminal still has the keyboard: Tab did not move the
        // focus to the next control, and Escape did not give it up.
        frame(&mut app, &ctx, SIZE);
        assert!(app.terminal.captures_keyboard());
    }

    /// The reason the window's shortcuts stand down while a terminal has the
    /// keyboard. `Ctrl+R` is "search my history" to anyone in a shell; here it
    /// was about to be "run every backup job".
    #[test]
    fn ctrl_r_in_a_terminal_is_the_shells_and_runs_no_job() {
        let (mut app, ctx, handler) = with_a_terminal();
        frame_with(&mut app, &ctx, CTRL, vec![press(Key::R, CTRL)]);
        assert_eq!(typed(&app), b"\x12");
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            frame(&mut app, &ctx, SIZE);
        }
        assert_eq!(handler.calls("job.run"), 0, "a key typed into a shell started a backup");

        // The control: with the dock closed, the same key is the window's.
        let (mut app, ctx, handler) = seeded_app();
        app.go(gui::nav::Route::Dashboard);
        frame(&mut app, &ctx, SIZE);
        frame_with(&mut app, &ctx, CTRL, vec![press(Key::R, CTRL)]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline && handler.calls("job.run") == 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            frame(&mut app, &ctx, SIZE);
        }
        assert!(handler.calls("job.run") > 0, "Ctrl+R stopped working outside the terminal");
    }

    #[test]
    fn the_text_size_keys_change_the_terminal_and_stop_at_the_limits() {
        let (mut app, ctx, _handler) = with_a_terminal();
        assert_eq!(app.terminal.font_size(), 13.0);
        frame_with(&mut app, &ctx, CTRL, vec![press(Key::Equals, CTRL)]);
        assert_eq!(app.terminal.font_size(), 14.0);
        for _ in 0..40 {
            frame_with(&mut app, &ctx, CTRL, vec![press(Key::Equals, CTRL)]);
        }
        assert_eq!(app.terminal.font_size(), 24.0);
        for _ in 0..40 {
            frame_with(&mut app, &ctx, CTRL, vec![press(Key::Minus, CTRL)]);
        }
        assert_eq!(app.terminal.font_size(), 10.0);
        frame_with(&mut app, &ctx, CTRL, vec![press(Key::Num0, CTRL)]);
        assert_eq!(app.terminal.font_size(), 13.0);
        assert_eq!(typed(&app), b"", "a text-size key was also sent to the shell");
        // The window's own zoom must not have moved with it.
        assert_eq!(ctx.zoom_factor(), 1.0);
    }

    #[test]
    fn a_tab_splits_into_the_shapes_the_design_allows_and_no_further() {
        let (mut app, ctx, _handler) = with_a_terminal();
        app.terminal.split(Axis::SideBySide);
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.pane_count(), 2);
        // The new pane has the focus. Beside its sibling, it can only be
        // split the other way.
        app.terminal.split(Axis::SideBySide);
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.pane_count(), 2, "three panes in a row were allowed");
        app.terminal.split(Axis::Stacked);
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.pane_count(), 3);
        // And a pane that is already a half of a half is as deep as it goes.
        app.terminal.split(Axis::SideBySide);
        app.terminal.split(Axis::Stacked);
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.pane_count(), 3);
    }

    #[test]
    fn closing_the_last_pane_leaves_the_dock_open_and_empty() {
        let (mut app, ctx, _handler) = with_a_terminal();
        app.terminal.split(Axis::SideBySide);
        frame(&mut app, &ctx, SIZE);
        frame(&mut app, &ctx, SIZE);
        frame_with(&mut app, &ctx, CTRL_SHIFT, vec![press(Key::W, CTRL_SHIFT)]);
        assert_eq!(app.terminal.pane_count(), 1);
        frame(&mut app, &ctx, SIZE);
        frame(&mut app, &ctx, SIZE);
        frame_with(&mut app, &ctx, CTRL_SHIFT, vec![press(Key::W, CTRL_SHIFT)]);
        assert_eq!(app.terminal.tab_count(), 0);
        assert!(app.terminal.is_open());
        frame(&mut app, &ctx, SIZE);
        assert!(!app.terminal.captures_keyboard());
    }

    #[test]
    fn a_paste_of_more_than_one_line_waits_for_an_answer() {
        let (mut app, ctx, _handler) = with_a_terminal();
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Paste("echo one".into())]);
        assert_eq!(typed(&app), b"echo one");

        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Paste("cd /\nrm -rf *".into())]);
        assert!(app.terminal.paste_is_pending());
        assert_eq!(typed(&app), b"echo one", "a multi-line paste ran before it was confirmed");

        // Nothing typed while the question is up reaches the shell either.
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Text("y".into())]);
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![press(Key::Enter, Modifiers::NONE)]);
        assert!(app.terminal.paste_is_pending());
        assert_eq!(typed(&app), b"echo one");

        frame_with(&mut app, &ctx, Modifiers::NONE, vec![press(Key::Escape, Modifiers::NONE)]);
        assert!(!app.terminal.paste_is_pending());
        assert_eq!(typed(&app), b"echo one", "Escape pasted");

        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Paste("a\nb".into())]);
        app.terminal.answer_paste(true);
        assert_eq!(typed(&app), b"echo onea\rb");
    }

    #[test]
    fn the_dock_takes_no_input_while_the_vault_is_locked() {
        let (mut app, ctx, _handler) = with_a_terminal();
        if let Some(s) = &mut app.data.snapshot {
            s.unlocked = false;
        }
        frame(&mut app, &ctx, SIZE);
        assert!(!app.terminal.captures_keyboard());
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Text("whoami".into())]);
        assert_eq!(typed(&app), b"", "text typed at the lock screen reached a shell");
        // The shell is still there when the vault opens again.
        assert_eq!(app.terminal.tab_count(), 1);
    }

    #[test]
    fn a_modal_takes_the_keyboard_from_the_terminal() {
        let (mut app, ctx, _handler) = with_a_terminal();
        let modal = gui::modals::Modal::every(&app.data).into_iter().next().expect("a modal");
        app.open_modal(modal);
        frame(&mut app, &ctx, SIZE);
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Text("x".into())]);
        assert_eq!(typed(&app), b"");
    }

    #[test]
    fn a_terminal_can_be_opened_in_a_folder_or_with_a_command() {
        let (mut app, ctx, _handler) = seeded_app();
        app.terminal.open_terminal_at(&std::env::temp_dir());
        frame(&mut app, &ctx, SIZE);
        assert!(app.terminal.is_open());
        assert_eq!(app.terminal.tab_count(), 1);

        let argv: Vec<String> = ["docker", "--context", "default", "exec", "-it", "abc123", "sh"]
            .map(String::from)
            .into();
        app.terminal.open_with_argv("web-1", &argv, None).expect("a command to run");
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.tab_count(), 2);

        assert!(app.terminal.open_with_argv("nothing", &[], None).is_err());
        assert!(app.terminal.open_with_argv("nothing", &[String::new()], None).is_err());
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.tab_count(), 2);
    }

    #[test]
    fn inserted_text_is_typed_but_never_run() {
        use gui::terminal::InsertRefused;
        let (mut app, ctx, _handler) = with_a_terminal();
        assert_eq!(app.terminal.insert_into_focused("git status"), Ok(()));
        assert_eq!(typed(&app), b"git status");
        assert_eq!(app.terminal.insert_into_focused("git status\n"), Err(InsertRefused::WouldRun));
        assert_eq!(typed(&app), b"git status");
        frame(&mut app, &ctx, SIZE);

        let (mut app, _ctx, _handler) = seeded_app();
        assert_eq!(app.terminal.insert_into_focused("ls"), Err(InsertRefused::NoTerminal));
    }

    #[test]
    fn every_screen_renders_with_the_dock_open_split_and_maximised() {
        for theme in [superbackup_core::model::Theme::Light, superbackup_core::model::Theme::Dark] {
            let (mut app, ctx, _handler) = with_a_terminal();
            app.data.settings.theme = theme;
            app.terminal.split(Axis::Stacked);
            for size in [SIZE, egui::vec2(900.0, 600.0), egui::vec2(320.0, 200.0)] {
                for route in gui::nav::Route::every() {
                    app.go(route.clone());
                    frame(&mut app, &ctx, size);
                }
            }
            app.terminal.maximise(true);
            for size in [SIZE, egui::vec2(900.0, 600.0), egui::vec2(320.0, 200.0)] {
                frame(&mut app, &ctx, size);
                frame(&mut app, &ctx, size);
            }
            assert!(app.terminal.is_maximised());
            // The empty state, too.
            app.terminal.maximise(false);
            for _ in 0..4 {
                frame_with(&mut app, &ctx, CTRL_SHIFT, vec![press(Key::W, CTRL_SHIFT)]);
                frame(&mut app, &ctx, SIZE);
            }
            frame(&mut app, &ctx, egui::vec2(900.0, 600.0));
        }
    }

    /// The dock must not cost a laptop its battery: a terminal with nothing
    /// happening in it asks for no frames at all.
    #[test]
    fn an_idle_terminal_asks_for_no_repaints() {
        let (mut app, ctx, _handler) = with_a_terminal();
        if let Some(s) = &mut app.data.snapshot {
            s.active_runs.clear();
        }
        app.data.settings.auto_lock_minutes = 0;
        app.toasts.clear();
        for _ in 0..5 {
            frame(&mut app, &ctx, SIZE);
        }
        let output = frame_with(&mut app, &ctx, Modifiers::NONE, Vec::new());
        assert!(
            output
                .viewport_output
                .values()
                .all(|v| v.repaint_delay >= std::time::Duration::from_secs(1)),
            "an idle terminal scheduled a repaint"
        );
    }
}

/// The one test in this file that starts a real shell, and so the only one
/// that shows the dock, the pseudo-terminal and a real program working
/// together. It is run by hand:
///
/// ```text
/// cargo test -p superbackup --test gui_app -- --ignored a_real_shell
/// ```
///
/// It is not run with the rest because a dock that has been told it is the
/// application's also looks for the machine's WSL distributions, which means
/// running a program this test does not control.
#[test]
#[ignore = "starts a real shell and looks for the machine's own"]
fn a_real_shell_in_the_dock_runs_what_is_typed() {
    use egui::{Event, Key, Modifiers};
    use std::time::{Duration, Instant};

    const SIZE: egui::Vec2 = egui::vec2(1100.0, 720.0);
    let dir = std::env::temp_dir().join(format!("superbackup-dock-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("a scratch directory");

    let (mut app, ctx, _handler) = seeded_app();
    app.go(gui::nav::Route::Dashboard);
    app.terminal.attach(&dir);
    // The plainest shell there is, told to run nothing of the user's.
    let argv: Vec<String> = if cfg!(windows) {
        let root = std::env::var("SystemRoot").expect("SystemRoot");
        vec![format!(r"{root}\System32\cmd.exe"), "/d".into()]
    } else {
        vec!["/bin/sh".into()]
    };
    app.terminal.open_with_argv("test shell", &argv, Some(&dir)).expect("a command");
    for _ in 0..3 {
        frame(&mut app, &ctx, SIZE);
    }
    assert_eq!(app.terminal.sessions_alive(), 1);
    assert!(app.terminal.captures_keyboard());

    let send = |app: &mut App, text: &str| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            events: vec![
                Event::Text(text.to_string()),
                Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.frame(ctx));
    };

    send(&mut app, "echo got:hello");
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut seen = String::new();
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
        frame(&mut app, &ctx, SIZE);
        seen = app.terminal.focused_text().unwrap_or_default();
        // On a line of its own: the command line that was typed has the
        // same words in it, after `echo`.
        if seen.lines().any(|line| line.trim() == "got:hello") {
            break;
        }
    }
    assert!(
        seen.lines().any(|line| line.trim() == "got:hello"),
        "the shell did not run what was typed. It shows:\n{seen}"
    );

    send(&mut app, "exit");
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline && app.terminal.sessions_alive() > 0 {
        std::thread::sleep(Duration::from_millis(25));
        frame(&mut app, &ctx, SIZE);
    }
    assert_eq!(app.terminal.sessions_alive(), 0, "the shell did not exit");
    frame(&mut app, &ctx, SIZE);
    let seen = app.terminal.focused_text().unwrap_or_default();
    assert!(seen.contains("[process exited with code 0]"), "no exit line:\n{seen}");

    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
