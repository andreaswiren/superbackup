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

/// Every route, laid out in each of the ten built-in themes, and again under
/// each accent swatch on the two defaults. A theme is data, so "it renders" is
/// not in doubt for any one of them — what this catches is a screen that
/// reaches for a colour the palette does not have, in a theme nobody had on
/// screen when they wrote it.
#[test]
fn every_screen_renders_in_every_built_in_theme() {
    let built_in = gui::themes::built_in();
    for theme in &built_in.themes {
        let (mut app, ctx, _handler) = seeded_app();
        app.data.settings.theme = if theme.dark {
            superbackup_core::model::Theme::Dark
        } else {
            superbackup_core::model::Theme::Light
        };
        // Choosing makes the preference this window's own, so the mode has to be
        // chosen with it: the old setting above is no longer consulted.
        app.look.set_mode(app.data.settings.theme).expect("a mode can be chosen");
        app.look.set_theme(&theme.id).expect("a built-in theme can be chosen");
        for route in gui::nav::Route::every() {
            app.go(route.clone());
            frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
        }
        assert_eq!(app.look.current().theme_id, theme.id);
        assert_eq!(gui::theme::tokens(&ctx), theme.tokens(None), "{}", theme.id);
    }
    for swatch in &built_in.accents {
        let (mut app, ctx, _handler) = seeded_app();
        app.look
            .set_accent(gui::appearance::Accent::Swatch(swatch.id.clone()))
            .expect("a swatch can be chosen");
        app.go(gui::nav::Route::Settings(gui::nav::SettingsSection::Appearance));
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
        app.go(gui::nav::Route::Dashboard);
        frame(&mut app, &ctx, egui::vec2(1100.0, 720.0));
    }
}

/// The editor, with a theme open: the whole window wears the draft, a change
/// to a seed is on screen in the next frame, and Cancel puts back exactly the
/// palette that was there before — nothing about the draft was ever saved.
#[test]
fn the_theme_editor_previews_on_the_whole_window_and_cancel_restores_exactly() {
    let scratch =
        std::env::temp_dir().join(format!("sb-gui-editor-{}", uuid::Uuid::new_v4().simple()));
    let (mut app, ctx, _handler) = seeded_app();
    app.look = gui::appearance::Look::open_at(scratch.clone());
    app.look.set_mode(superbackup_core::model::Theme::Dark).expect("saved");
    let size = egui::vec2(1100.0, 720.0);
    frame(&mut app, &ctx, size);
    let before = gui::theme::tokens(&ctx);
    assert_eq!(before, gui::theme::Tokens::dark());

    let id = app.look.library.duplicate("graphite", "Mine").expect("created");
    app.look.library_changed();
    app.open_theme_editor(&id);
    assert_eq!(*app.nav.current(), gui::nav::Route::ThemeEditor);
    frame(&mut app, &ctx, size);
    assert_eq!(gui::theme::tokens(&ctx), before, "an unchanged copy looks like its original");

    let canvas = gui::theme::parse_hex("#203040").expect("a colour");
    app.screens.appearance.editor.as_mut().expect("open").set_seed(1, canvas);
    frame(&mut app, &ctx, size);
    assert_eq!(gui::theme::tokens(&ctx).bg_canvas, canvas, "the draft is on the whole window");
    // …and on disk the theme is still what it was.
    let on_disk = gui::theme_library::Library::load(scratch.join("themes"));
    assert_eq!(on_disk.custom(&id).expect("saved").def.seeds, gui::theme::Seeds::graphite());

    app.close_theme_editor();
    frame(&mut app, &ctx, size);
    assert_eq!(gui::theme::tokens(&ctx), before, "cancel restores exactly");
    assert_eq!(
        *app.nav.current(),
        gui::nav::Route::Settings(gui::nav::SettingsSection::Appearance)
    );
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Leaving the editor with unsaved changes — by the sidebar, a shortcut,
/// anything — brings the window back and asks, once. Saved changes do not.
#[test]
fn leaving_the_editor_with_unsaved_changes_asks_before_dropping_them() {
    let scratch =
        std::env::temp_dir().join(format!("sb-gui-leave-{}", uuid::Uuid::new_v4().simple()));
    let (mut app, ctx, _handler) = seeded_app();
    app.look = gui::appearance::Look::open_at(scratch.clone());
    let size = egui::vec2(1100.0, 720.0);
    let id = app.look.library.duplicate("graphite", "Mine").expect("created");
    app.look.library_changed();
    app.open_theme_editor(&id);
    frame(&mut app, &ctx, size);

    let teal = gui::theme::parse_hex("#45B8AC").expect("a colour");
    app.screens.appearance.editor.as_mut().expect("open").set_seed(7, teal);
    app.go(gui::nav::Route::Jobs);
    frame(&mut app, &ctx, size);
    assert_eq!(*app.nav.current(), gui::nav::Route::ThemeEditor, "brought back");
    assert_eq!(app.screens.appearance.leaving, Some(gui::nav::Route::Jobs), "and asked");
    assert!(app.screens.appearance.editor.is_some(), "with the changes intact");

    // Saved, there is nothing to ask about.
    app.screens.appearance.leaving = None;
    app.save_theme();
    let saved = gui::theme_library::Library::load(scratch.join("themes"));
    assert_eq!(saved.custom(&id).expect("saved").def.seeds.accent, teal);
    app.go(gui::nav::Route::Jobs);
    frame(&mut app, &ctx, size);
    assert_eq!(*app.nav.current(), gui::nav::Route::Jobs);
    assert!(app.screens.appearance.editor.is_none());
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Import and export through the screen's own paths, in a temp folder: an
/// exported draft is what was on screen, and importing it opens the editor on
/// a copy with its own id.
#[test]
fn a_theme_exported_from_the_editor_imports_as_a_new_theme() {
    let scratch =
        std::env::temp_dir().join(format!("sb-gui-exchange-{}", uuid::Uuid::new_v4().simple()));
    let (mut app, ctx, _handler) = seeded_app();
    app.look = gui::appearance::Look::open_at(scratch.clone());
    let size = egui::vec2(1100.0, 720.0);
    let id = app.look.library.duplicate("sage", "Sage Mine").expect("created");
    app.look.library_changed();
    app.open_theme_editor(&id);
    let shell = gui::theme::parse_hex("#C9D4C5").expect("a colour");
    app.screens.appearance.editor.as_mut().expect("open").set_seed(0, shell);
    let draft = app.screens.appearance.editor.as_ref().expect("open").draft.clone();

    let file = scratch.join("exported.json");
    app.export_theme_to(&draft, &file);
    assert_eq!(gui::theme_library::read_theme(&file).expect("a theme file").seeds.shell, shell);

    app.close_theme_editor();
    app.import_theme_from(&file);
    frame(&mut app, &ctx, size);
    let open = app.screens.appearance.editor.as_ref().expect("the import is opened");
    assert_eq!(open.saved.id, "sage-mine-2", "the id was taken, so it got a suffix");
    assert_eq!(open.saved.seeds.shell, shell);
    assert_eq!(app.look.library.custom.len(), 2);
    let _ = std::fs::remove_dir_all(&scratch);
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

/// How many frames in a row have to be quiet for the window to count as idle.
///
/// More than one, because the claim is about a state and not about a frame; and
/// more than two, because egui answers every immediate repaint request with two
/// frames, so anything that asked once would still be showing in the second.
const IDLE_FRAMES: usize = 5;

/// An idle window schedules nothing, frame after frame.
///
/// # What this used to assume
///
/// It drew two frames on one context and required the second to ask for no
/// repaint within a second. That is only true of a window nothing else is
/// talking to, and this one is not such a window: on its first frame it asks
/// the daemon, once, whether there is an update. The answer comes back on the
/// worker thread, and the worker wakes the interface for it with
/// `request_repaint()` — which is correct, is the one wake `gui/daemon.rs`
/// exists to make, and is precisely a repaint with no delay at all.
///
/// So the test was a race between the two frames and that wake, and it passed
/// for as long as the frames won. They usually did: the worker passes an
/// answer on when it next looks at its queue, up to 25 ms later, and on an
/// idle machine both frames were drawn and the test had returned by then.
/// Hold the second frame back by 10 ms and it still passed forty times in
/// forty; by 20 ms it failed nine times; by 40 ms, all forty, with `daemon.rs`
/// as the recorded cause of the repaint. A runner drawing every other window
/// in this file on two cores holds it back by more than that now and then,
/// which is the whole of what happened to 0.11.1: 3 failures in 125 such runs.
/// Once the terminal dock and the new shell were in the window it was 12 in
/// 100, each of them that one wake, and the test failed on two platforms in
/// the same CI run. Nothing was wasting a battery.
///
/// It was then made to draw until five frames in a row were quiet, on the
/// same shared context. That takes the race out, and most of the test with
/// it: the worker passes answers on a tick at a time, five quiet frames fit
/// between one wake and the next, and how many wakes there are stops
/// mattering. Against a window deliberately caught in an endless exchange with
/// the daemon, every answer provoking another question, it passed thirty
/// times in thirty.
///
/// # What it does instead
///
/// The two things that can ask for a repaint are kept apart, because only one
/// of them is this test's subject.
///
/// The worker is given a context of its own to wake — `Bridge::spawn` takes a
/// context for that purpose and nothing else — and the window is drawn on a
/// second one the worker has no handle to. What a frame's output says is then
/// what the *interface* scheduled, and no thread can change it.
///
/// And the wake is waited for rather than raced. It is the only way to know the
/// opening question has been answered, so the window is checked on both sides
/// of it: idle while the answer is outstanding, and still idle once it is in.
///
/// One answer waking the window once is the design. Answers that never stop
/// coming would be the fault this test exists for, arriving by the one route
/// the drawing context can no longer see, so that is looked for separately at
/// the end: an idle window stops asking the daemon for things.
#[test]
fn an_idle_window_asks_for_no_repaints() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    // The context the worker wakes. egui calls this back whenever a repaint
    // request brings the deadline forward, which the first one always does.
    let woken = egui::Context::default();
    let wakes = Arc::new(AtomicUsize::new(0));
    {
        let wakes = wakes.clone();
        woken.set_request_repaint_callback(move |_| {
            wakes.fetch_add(1, Ordering::SeqCst);
        });
    }

    let handler = Arc::new(MockHandler::new());
    let mut app = App::new_with_daemon(&woken, Arc::new(MockDaemon::new(handler.clone())));
    fixtures::seed(&mut app.data);
    app.preview_mode();
    app.go(gui::nav::Route::Dashboard);
    if let Some(s) = &mut app.data.snapshot {
        s.active_runs.clear();
    }
    app.toasts.clear();
    // Two empty passes put `woken` into the state of a window that has drawn
    // and gone to sleep. A context that has never run one still owes its
    // opening pair of frames, and while it does a repaint request brings no
    // deadline forward and the callback above is not called.
    for _ in 0..2 {
        let _ = woken.run(egui::RawInput::default(), |_| {});
    }
    let before_the_first_frame = wakes.load(Ordering::SeqCst);

    // The context the window is drawn on. `new_with_daemon` installed the
    // fonts on the one it was given; this one needs them too, and nothing
    // else — the style and the tokens are installed by `frame` itself.
    let ctx = egui::Context::default();
    ctx.set_fonts(gui::theme::fonts());
    let size = egui::vec2(1100.0, 720.0);
    let draw = |app: &mut App| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| app.frame(ctx));
        output.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or_default()
    };
    let assert_idle = |app: &mut App, when: &str| {
        for nth in 1..=IDLE_FRAMES {
            let delay = draw(app);
            assert!(
                delay >= std::time::Duration::from_secs(1),
                "an idle window must not schedule a repaint: a laptop should not lose an hour \
                 of battery to it. Frame {nth} {when} asked for one in {delay:?}."
            );
        }
    };

    // The first frame of any egui context asks for a second, and this one also
    // sends the opening question. Neither is the window being busy.
    draw(&mut app);
    assert_idle(&mut app, "after the window opened");

    // The answer. Waited for by its effect — the worker waking the interface —
    // because that is the last thing the worker does with it.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while wakes.load(Ordering::SeqCst) == before_the_first_frame
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        handler.calls("app.update_check"),
        1,
        "the window asks about updates once when it opens; if that has changed, so has what \
         this test is waiting for"
    );
    assert!(
        wakes.load(Ordering::SeqCst) > before_the_first_frame,
        "the worker never woke the interface for the daemon's answer, so a real window would \
         sit on it until something else caused a frame"
    );

    // The frame that takes the answer in, and the ones after it.
    assert_idle(&mut app, "after the daemon answered");

    // And the conversation is over.
    //
    // Keeping the worker's wakes off the drawing context makes this test
    // blind to one way of never going idle: a frame that asks the daemon
    // something, whose answer wakes the window, whose next frame asks again.
    // Each of those frames schedules nothing, and the window still never
    // sleeps. So the daemon is asked what it has been asked: frames are drawn
    // until three rounds of them in a row have sent it nothing.
    //
    // The pause is for the worker, which looks at its queue every 25 ms, to
    // pass on anything a frame sent. It errs in one direction only. A window
    // that has stopped asking passes however slow the machine is, because
    // there is nothing to arrive late; one that keeps asking would have to go
    // unheard three times running to be missed.
    let asked = || handler.all_calls().values().sum::<u32>();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut so_far = asked();
    let mut quiet_rounds = 0;
    while quiet_rounds < 3 && std::time::Instant::now() < deadline {
        assert_idle(&mut app, "once the daemon had nothing more to say");
        std::thread::sleep(std::time::Duration::from_millis(60));
        let now = asked();
        if now == so_far {
            quiet_rounds += 1;
        } else {
            quiet_rounds = 0;
            so_far = now;
        }
    }
    assert!(
        quiet_rounds >= 3,
        "an idle window went on asking the daemon for things, and every answer wakes it: {:?}",
        handler.all_calls()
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

/// Write only the shots whose names start with one of the comma-separated
/// prefixes in `SUPERBACKUP_SHOTS`, for looking at one screen while working
/// on it without redrawing all of them:
/// `SUPERBACKUP_SHOTS=70,72 cargo test -p superbackup --test gui_app -- --ignored shots_named`.
/// Does nothing when the variable is not set.
#[test]
#[ignore = "writes design/screenshots"]
fn shots_named() {
    let Ok(wanted) = std::env::var("SUPERBACKUP_SHOTS") else {
        return;
    };
    let wanted: Vec<&str> = wanted.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
    for shot in gui::render::gallery() {
        if wanted.iter().any(|prefix| shot.name.starts_with(prefix)) {
            let path = format!("../../design/screenshots/{}.png", shot.name);
            gui::render::capture(&shot).save(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        }
    }
}

/// Write only the sheet that shows the Containers list in every built-in
/// theme.
#[test]
#[ignore = "writes design/screenshots"]
fn containers_theme_strip() {
    let path = format!("../../design/screenshots/{}.png", gui::render::CONTAINERS_STRIP);
    gui::render::containers_strip().save(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
}

/// Write only the sheet that shows the grouped sidebar and a settings page
/// in every built-in theme.
#[test]
#[ignore = "writes design/screenshots"]
fn sections_theme_strip() {
    let path = format!("../../design/screenshots/{}.png", gui::render::SECTIONS_STRIP);
    gui::render::sections_strip().save(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
}

/// Write only the icon sheets, which takes seconds where the whole gallery
/// takes minutes.
///
/// This is the loop for adding an icon: vendor the file, add its line to the
/// table in `gui/icons.rs`, run
/// `cargo test -p superbackup --test gui_app -- --ignored icon_sheets`, and
/// look at `design/screenshots/icons.png`. A path that was parsed wrongly is
/// obvious to the eye in a way it is not to any assertion.
#[test]
#[ignore = "writes design/screenshots"]
fn icon_sheets() {
    for (name, pixels_per_point) in gui::render::ICON_SHEETS {
        let path = format!("../../design/screenshots/{name}.png");
        gui::render::icon_sheet(pixels_per_point)
            .save(&path)
            .unwrap_or_else(|e| panic!("{path}: {e}"));
    }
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

/// A sheet is as wide as its size class, and what is in it wraps to that.
///
/// The confirmation for removing a destination has a checkbox that names the
/// repository's folder. Laid out on one line it was wider than the sheet's
/// own header, rule and buttons, and the sheet grew lopsided around it.
#[test]
fn a_checkbox_that_names_a_long_path_wraps_inside_its_sheet() {
    fn texts(shape: &egui::Shape, into: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                into.push((text.galley.text().to_string(), text.visual_bounding_rect()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, into)),
            _ => {}
        }
    }

    let size = egui::vec2(1100.0, 720.0);
    let (mut app, ctx, _handler) = seeded_app();
    app.go(gui::nav::Route::Destinations);
    let confirm = gui::modals::remove_destination_confirm(&app.data, fixtures::DEST_LOCAL);
    app.open_modal(gui::modals::Modal::Confirm(confirm));
    for _ in 0..12 {
        frame(&mut app, &ctx, size);
    }
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ctx| app.frame(ctx),
    );
    let mut found = Vec::new();
    for clipped in &output.shapes {
        texts(&clipped.shape, &mut found);
    }
    let rect_of = |start: &str| {
        found
            .iter()
            .find(|(text, _)| text.starts_with(start))
            .unwrap_or_else(|| panic!("{start:?} is not on screen: {found:?}"))
            .1
    };
    // The paragraph starts at the sheet's inner left edge; nothing in the
    // sheet may end further from it than the sheet is wide.
    let body = rect_of("This removes the destination");
    let label = rect_of("Also delete the repository files at");
    let reach = label.right() - body.left();
    assert!(
        reach <= gui::widgets::ModalSize::Small.width(),
        "the checkbox's label reaches {reach:.0} points across a sheet {} wide",
        gui::widgets::ModalSize::Small.width()
    );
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
        // The daemon's replies wake the window from another thread, whenever
        // they happen to land, and a wake that lands just before a frame
        // makes that frame ask for another. That is not the terminal's
        // doing and not this test's subject, so it is waited out: what is
        // asserted is that the window *becomes* idle and stays idle, which
        // a terminal that kept asking for frames never would.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut quiet = 0;
        while quiet < 5 && std::time::Instant::now() < deadline {
            let output = frame_with(&mut app, &ctx, Modifiers::NONE, Vec::new());
            let idle = output
                .viewport_output
                .values()
                .all(|v| v.repaint_delay >= std::time::Duration::from_secs(1));
            if idle {
                quiet += 1;
            } else {
                quiet = 0;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        assert!(quiet >= 5, "an idle terminal kept scheduling repaints");
    }

    // -- administrator terminals ------------------------------------------
    //
    // Scripted, every one of them: no test here asks Windows for anything.
    // What is tested is what the dock does with an administrator's pane
    // once it has one, and with each answer Windows can give.

    /// A window with an ordinary tab and an administrator's tab, the second
    /// selected and holding the keyboard.
    fn with_an_administrator_terminal() -> (App, egui::Context, Arc<MockHandler>) {
        let (mut app, ctx, handler) = seeded_app();
        app.go(gui::nav::Route::Dashboard);
        app.terminal.demo_elevation();
        app.terminal.open_profile("pwsh", false);
        app.terminal.open_profile("pwsh", true);
        for _ in 0..3 {
            frame(&mut app, &ctx, SIZE);
        }
        assert_eq!(app.terminal.tab_count(), 2);
        assert_eq!(app.terminal.elevated_panes(), 1);
        assert!(app.terminal.focused_is_elevated());
        assert!(app.terminal.captures_keyboard());
        // Its first line is superbackup's, saying what it is.
        let shown = app.terminal.focused_text().unwrap_or_default();
        assert_eq!(
            shown.lines().next().map(str::trim),
            Some(gui::terminal::copy::ELEVATED_BANNER),
            "{shown}"
        );
        let _ = app.terminal.focused_script().expect("a scripted terminal").take_written();
        (app, ctx, handler)
    }

    /// One frame of the dock alone, so that what it has to say can be read
    /// before the window turns it into a toast.
    fn dock_frame(app: &mut App, ctx: &egui::Context) -> Vec<String> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            app.terminal.show(ctx, true);
        });
        app.terminal.take_notices()
    }

    fn lock(app: &mut App) {
        if let Some(snapshot) = &mut app.data.snapshot {
            snapshot.unlocked = false;
        }
    }

    #[test]
    fn splitting_an_administrator_pane_opens_an_ordinary_shell() {
        for axis in [Axis::SideBySide, Axis::Stacked] {
            let (mut app, ctx, _handler) = with_an_administrator_terminal();
            app.terminal.split(axis);
            for _ in 0..3 {
                frame(&mut app, &ctx, SIZE);
            }
            assert_eq!(app.terminal.pane_count(), 2);
            assert!(!app.terminal.focused_is_elevated(), "a split inherited administrator rights");
            assert_eq!(app.terminal.elevated_panes(), 1);
            // The new pane is an ordinary one in every other way too.
            assert_eq!(app.terminal.insert_into_focused("git status"), Ok(()));
        }
    }

    #[test]
    fn only_the_keyboard_and_a_paste_reach_an_administrator_pane() {
        use gui::terminal::InsertRefused;
        let (mut app, ctx, _handler) = with_an_administrator_terminal();
        assert_eq!(app.terminal.insert_into_focused("git status"), Err(InsertRefused::Elevated));
        assert_eq!(typed(&app), b"", "text was inserted into an administrator's shell");

        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Text("w".into())]);
        assert_eq!(typed(&app), b"w");

        // A tab opened from a command line is never an administrator's,
        // whichever pane had the keyboard when it was asked for.
        let argv = ["wsl.exe".to_string(), "-d".to_string(), "Ubuntu".to_string()];
        app.terminal.open_with_argv("Ubuntu", &argv, None).expect("a command to run");
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.tab_count(), 3);
        assert!(!app.terminal.focused_is_elevated());
        assert_eq!(app.terminal.elevated_panes(), 1);
    }

    #[test]
    fn a_paste_into_an_administrator_pane_asks_even_when_asking_is_turned_off() {
        let (mut app, ctx, _handler) = with_an_administrator_terminal();
        app.terminal.set_confirm_multiline_paste(false);
        // Several lines, and one line that would run itself.
        for text in ["cd /\nrm -rf *", "format c:\r\n", "whoami\n"] {
            frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Paste(text.into())]);
            assert!(app.terminal.paste_is_pending(), "{text:?} was not asked about");
            assert_eq!(typed(&app), b"", "{text:?} reached an administrator's shell unasked");
            app.terminal.answer_paste(false);
            frame(&mut app, &ctx, SIZE);
            frame(&mut app, &ctx, SIZE);
            assert_eq!(typed(&app), b"", "a paste that was refused was pasted");
        }
        // A line with nothing to run it is typed, as it would be anywhere.
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Paste("whoami".into())]);
        assert!(!app.terminal.paste_is_pending());
        assert_eq!(typed(&app), b"whoami");

        // The switch that was turned off is the ordinary pane's, and there
        // it is honoured.
        app.terminal.split(Axis::SideBySide);
        for _ in 0..3 {
            frame(&mut app, &ctx, SIZE);
        }
        let _ = app.terminal.focused_script().expect("a scripted terminal").take_written();
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Paste("a\nb".into())]);
        assert!(!app.terminal.paste_is_pending());
        assert_eq!(typed(&app), b"a\rb");
    }

    #[test]
    fn locking_the_vault_closes_administrator_terminals_and_no_others() {
        let (mut app, ctx, _handler) = with_an_administrator_terminal();
        // An ordinary pane beside the administrator's, in the same tab.
        app.terminal.split(Axis::SideBySide);
        frame(&mut app, &ctx, SIZE);
        // And a request Windows has not answered.
        app.terminal.demo_elevation_pending();
        assert_eq!(app.terminal.elevations_pending(), 1);
        assert_eq!(app.terminal.sessions_alive(), 3);

        lock(&mut app);
        for _ in 0..3 {
            frame(&mut app, &ctx, SIZE);
        }
        assert_eq!(app.terminal.elevated_panes(), 0, "an administrator's shell outlived the lock");
        assert_eq!(app.terminal.elevations_pending(), 0, "a request outlived the lock");
        assert_eq!(app.terminal.tab_count(), 2);
        assert_eq!(app.terminal.pane_count(), 1);
        assert_eq!(app.terminal.sessions_alive(), 2, "an ordinary shell was closed by the lock");
        // Said once, however long the window stays locked.
        assert_eq!(
            app.terminal.take_notices(),
            [gui::terminal::copy::ELEVATED_CLOSED_ON_LOCK.to_string()]
        );
    }

    #[test]
    fn administrator_terminals_outlive_a_lock_only_where_the_owner_said_so() {
        let (mut app, ctx, _handler) = with_an_administrator_terminal();
        app.terminal.set_close_elevated_on_lock(false);
        app.terminal.demo_elevation_pending();
        lock(&mut app);
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.elevated_panes(), 1);
        assert_eq!(app.terminal.elevations_pending(), 1);
        assert!(app.terminal.take_notices().is_empty());
        // It is still not typed into from the lock screen.
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Text("whoami".into())]);
        assert_eq!(typed(&app), b"");
    }

    #[test]
    fn a_declined_prompt_is_answered_quietly_and_opens_nothing() {
        use superbackup_core::terminal::elevation::Elevation;
        let (mut app, ctx, _handler) = with_a_terminal();
        app.terminal.demo_elevation();
        app.terminal.demo_elevation_pending();
        // Waiting is not a terminal: nothing is opened on the strength of
        // having asked.
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.elevations_pending(), 1);
        assert_eq!(app.terminal.tab_count(), 1);
        assert!(!app.terminal.any_elevated());

        app.terminal.demo_elevation_answer(Some(Elevation::Declined));
        assert_eq!(
            dock_frame(&mut app, &ctx),
            [gui::terminal::copy::ELEVATION_DECLINED.to_string()]
        );
        assert_eq!(app.terminal.elevations_pending(), 0);
        assert_eq!(app.terminal.tab_count(), 1);
        assert!(!app.terminal.any_elevated());
        // And said once.
        assert!(dock_frame(&mut app, &ctx).is_empty());
    }

    #[test]
    fn a_request_that_fails_or_is_lost_says_why_and_opens_nothing() {
        use superbackup_core::terminal::elevation::Elevation;
        let (mut app, ctx, _handler) = with_a_terminal();
        app.terminal.demo_elevation();

        app.terminal.demo_elevation_pending();
        let failed = Elevation::Failed("the host did not call back".into());
        app.terminal.demo_elevation_answer(Some(failed));
        let said = dock_frame(&mut app, &ctx);
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("the host did not call back"), "{said:?}");

        app.terminal.demo_elevation_pending();
        app.terminal.demo_elevation_answer(None);
        let said = dock_frame(&mut app, &ctx);
        assert_eq!(said.len(), 1);
        assert!(said[0].contains(gui::terminal::copy::ELEVATION_LOST), "{said:?}");

        assert_eq!(app.terminal.elevations_pending(), 0);
        assert_eq!(app.terminal.tab_count(), 1);
        assert!(!app.terminal.any_elevated());
    }

    #[test]
    fn a_granted_prompt_opens_a_tab_that_is_marked_and_takes_the_keyboard() {
        use superbackup_core::terminal::elevation::Elevation;
        use superbackup_core::terminal::{Session, Size};
        let (mut app, ctx, _handler) = with_a_terminal();
        app.terminal.demo_elevation();
        app.terminal.demo_elevation_pending();
        let (session, script) = Session::scripted(Size::DEFAULT, Arc::new(|| {}));
        app.terminal.demo_elevation_answer(Some(Elevation::Opened(session)));
        for _ in 0..3 {
            frame(&mut app, &ctx, SIZE);
        }
        assert_eq!(app.terminal.elevations_pending(), 0);
        assert_eq!(app.terminal.tab_count(), 2);
        assert!(app.terminal.focused_is_elevated());
        assert!(app.terminal.captures_keyboard());

        let _ = script.take_written();
        frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Text("whoami".into())]);
        assert_eq!(script.written(), b"whoami");
    }

    /// A dock nobody asked an administrator's shell of has none and is
    /// waiting for none, whatever else is done with it.
    #[test]
    fn a_dock_starts_with_nothing_elevated_and_nothing_asked_for() {
        let (mut app, ctx, _handler) = seeded_app();
        app.terminal.set_open(true);
        frame(&mut app, &ctx, SIZE);
        assert_eq!(app.terminal.tab_count(), 0);
        assert_eq!(app.terminal.elevated_panes(), 0);
        assert_eq!(app.terminal.elevations_pending(), 0);
        app.terminal.new_tab();
        app.terminal.split(Axis::SideBySide);
        for _ in 0..3 {
            frame(&mut app, &ctx, SIZE);
        }
        assert_eq!(app.terminal.pane_count(), 2);
        assert!(!app.terminal.any_elevated());
    }

    #[test]
    fn the_administrator_states_render_at_every_size_in_both_themes() {
        for theme in [superbackup_core::model::Theme::Light, superbackup_core::model::Theme::Dark] {
            let (mut app, ctx, _handler) = with_an_administrator_terminal();
            app.data.settings.theme = theme;
            app.terminal.split(Axis::Stacked);
            app.terminal.demo_elevation_pending();
            app.terminal.demo_menu();
            frame_with(&mut app, &ctx, Modifiers::NONE, vec![Event::Paste("a\nb".into())]);
            for size in [SIZE, egui::vec2(900.0, 600.0), egui::vec2(320.0, 200.0)] {
                frame(&mut app, &ctx, size);
                frame(&mut app, &ctx, size);
            }
            app.terminal.maximise(true);
            for size in [SIZE, egui::vec2(320.0, 200.0)] {
                frame(&mut app, &ctx, size);
            }
        }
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

// ---------------------------------------------------------------------------
// The Google Drive setup
// ---------------------------------------------------------------------------
//
// Nothing here opens a browser or reaches Google. The window is in its
// screenshot mode, where "open this address" records the address instead, and
// the daemon is the mock, whose sign-in address points at a closed local port.

use gui::screens::google_setup;
use superbackup_core::google::SetupStep;

/// The right-most thing one frame draws.
fn widest_x(app: &mut App, ctx: &egui::Context, size: egui::Vec2) -> f32 {
    for _ in 0..2 {
        frame(app, ctx, size);
    }
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ctx| app.frame(ctx),
    );
    ctx.tessellate(output.shapes, 1.0)
        .iter()
        .filter_map(|p| match &p.primitive {
            egui::epaint::Primitive::Mesh(mesh) => {
                Some(mesh.vertices.iter().map(|v| v.pos.x).fold(0.0f32, f32::max))
            }
            _ => None,
        })
        .fold(0.0f32, f32::max)
}

/// Every step, at both supported window sizes, at its fullest: with the
/// refusal card a failed sign-in adds above it.
///
/// The route-level check above only ever sees step 1. The first version of
/// this screen passed it and still put the Continue button of every step
/// outside a default-sized window, because the instructions were laid out to
/// a fixed width beside a rail that had already taken a third of the room.
#[test]
fn no_step_of_the_google_setup_draws_outside_the_window() {
    for size in [egui::vec2(1100.0, 720.0), egui::vec2(900.0, 600.0)] {
        let (mut app, ctx, _handler) = seeded_app();
        fixtures::add_google(&mut app.data, true);
        for step in SetupStep::ALL {
            for waiting in [false, true] {
                app.screens.google_setup = google_setup::State::fresh(true);
                let state = &mut app.screens.google_setup;
                state.client_id =
                    "482913057746-k3f0q9d2m7v1x8b5.apps.googleusercontent.com".to_string();
                let error = superbackup_core::google::GoogleError::DriveApiDisabled {
                    project: Some("482913057746".into()),
                };
                let mut failure: superbackup_core::ipc::protocol::GoogleSignInFailure =
                    (&error).into();
                failure.fix_step = Some(step);
                state.sent_back = Some(failure);
                if step == SetupStep::Done {
                    state.provider = Some(fixtures::PROVIDER_GOOGLE);
                    state.folder = google_setup::Folder::Ready(
                        superbackup_core::ipc::protocol::GoogleFolderReply {
                            provider_id: fixtures::PROVIDER_GOOGLE,
                            folder_id: "1FolderIdExampleOnly_0123456789".into(),
                            folder_path: "Superbackup/andreas-pc-a3f9c2d1".into(),
                            created: true,
                            repository_present: true,
                        },
                    );
                }
                if waiting {
                    state.sign_in = google_setup::SignIn::Waiting {
                        session: "test".into(),
                        auth_url: "http://127.0.0.1:9/o/oauth2/v2/auth".into(),
                        gives_up_at: None,
                    };
                    // Never due, so the frame asks the daemon nothing.
                    state.last_poll =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
                }
                state.goto(step);
                app.go(gui::nav::Route::GoogleSetup);
                let widest = widest_x(&mut app, &ctx, size);
                assert!(
                    widest <= size.x + 1.0,
                    "{step:?} (waiting: {waiting}) at {size:?} laid out to x={widest:.0}, past \
                     the window edge"
                );
            }
        }
        assert!(
            app.screens.google_setup.opened.is_empty(),
            "drawing the setup must not open anything"
        );
    }
}

/// The route chooser and the pages a finished setup leaves behind.
#[test]
fn the_google_drive_pages_fit_the_window_with_and_without_a_saved_account() {
    for size in [egui::vec2(1100.0, 720.0), egui::vec2(900.0, 600.0)] {
        for saved in [false, true] {
            let (mut app, ctx, _handler) = seeded_app();
            if saved {
                fixtures::add_google(&mut app.data, true);
            }
            // A Google Drive destination with no account chosen: the editor
            // shows the two routes.
            app.screens.destination_editor.gdrive = Some(Vec::new());
            app.screens.destination_editor.begin(4, Default::default(), None, None, "pc");
            app.go(gui::nav::Route::DestinationDraft);
            frame(&mut app, &ctx, size);
            let draft = app.screens.destination_editor.draft.as_ref().expect("a draft");
            assert!(matches!(
                draft.kind,
                superbackup_core::model::DestinationKind::GoogleDrive { .. }
            ));
            let widest = widest_x(&mut app, &ctx, size);
            assert!(widest <= size.x + 1.0, "chooser (saved: {saved}) at {size:?}: x={widest:.0}");
            if saved {
                for route in [
                    gui::nav::Route::DestinationEditor(fixtures::DEST_GOOGLE),
                    gui::nav::Route::ProviderEditor(fixtures::PROVIDER_GOOGLE),
                    gui::nav::Route::Providers,
                    gui::nav::Route::Destinations,
                ] {
                    app.go(route.clone());
                    let widest = widest_x(&mut app, &ctx, size);
                    assert!(widest <= size.x + 1.0, "{route:?} at {size:?}: x={widest:.0}");
                }
            }
        }
    }
}

/// Pressing "Sign in with Google" asks the daemon, and what comes back is
/// acted on: the address is opened (here, recorded), the secret is forgotten
/// by the window, and when the daemon later says the sign-in ended the
/// waiting stops.
#[test]
fn starting_a_google_sign_in_opens_the_daemons_address_and_forgets_the_secret() {
    let (mut app, ctx, handler) = seeded_app();
    let size = egui::vec2(1100.0, 720.0);
    app.screens.google_setup = google_setup::State::fresh(true);
    let state = &mut app.screens.google_setup;
    state.client_id = "482913057746-k3f0q9d2m7v1x8b5.apps.googleusercontent.com".to_string();
    state.client_secret = "GOCSPX-ExampleOnlyNotReal_0123456789".to_string();
    state.name = "Google Drive".to_string();
    state.goto(SetupStep::SignIn);
    app.go(gui::nav::Route::GoogleSetup);
    app.start_google_sign_in();
    assert!(app.screens.busy(), "a sign-in in progress is something the window is waiting on");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline && app.screens.google_setup.opened.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(20));
        frame(&mut app, &ctx, size);
    }
    assert_eq!(handler.calls("google.sign_in_start"), 1);
    assert_eq!(
        app.screens.google_setup.opened,
        vec!["http://127.0.0.1:9/o/oauth2/v2/auth?state=mock".to_string()],
        "the address the daemon gave is the one address that is opened"
    );
    assert!(
        app.screens.google_setup.client_secret.is_empty(),
        "the window kept the client secret after the daemon had it"
    );

    // The mock ends every sign-in as cancelled the first time it is asked.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline
        && app.screens.google_setup.sign_in != google_setup::SignIn::Cancelled
    {
        std::thread::sleep(std::time::Duration::from_millis(50));
        frame(&mut app, &ctx, size);
    }
    assert_eq!(app.screens.google_setup.sign_in, google_setup::SignIn::Cancelled);
    assert!(handler.calls("google.sign_in_status") >= 1);
    assert!(!app.screens.busy());
    assert_eq!(app.screens.google_setup.opened.len(), 1, "nothing was opened a second time");
}

/// The grouped sidebar and the structured Settings screen
/// (`design/redesign/sections/SECTIONS_SPEC.md` §2, §3, §10, §15.2).
mod sections_and_settings {
    use super::*;
    use egui::{Event, Key, Modifiers};
    use gui::copy::set as old;
    use gui::copy_sections as words;
    use gui::nav::{
        ContainersPage, Group, Route, Section, SettingsAnchor, SettingsSection, WslPage,
    };
    use gui::sections::{self, Visibility};
    use gui::sidebar;

    const WIDE: egui::Vec2 = egui::vec2(1280.0, 800.0);

    /// A folder of this test's own, removed when the test ends. Never the
    /// per-user folder of the machine the test runs on.
    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new() -> Scratch {
            let dir = std::env::temp_dir()
                .join(format!("sb-gui-sections-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("a scratch folder");
            Scratch(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn frame_with(
        app: &mut App,
        ctx: &egui::Context,
        size: egui::Vec2,
        modifiers: Modifiers,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            modifiers,
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.frame(ctx))
    }

    /// One key, then a frame for what it did to be drawn.
    fn key(app: &mut App, ctx: &egui::Context, key: Key) {
        frame_with(app, ctx, WIDE, Modifiers::NONE, vec![press(key, Modifiers::NONE)]);
        frame(app, ctx, WIDE);
    }

    fn collect(shape: &egui::Shape, into: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => into.push(text.galley.text().to_string()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, into)),
            _ => {}
        }
    }

    /// Every piece of text the window painted, after enough frames for a
    /// measured row to have been measured.
    fn painted(app: &mut App, ctx: &egui::Context, size: egui::Vec2) -> Vec<String> {
        frame(app, ctx, size);
        frame(app, ctx, size);
        let output = frame_with(app, ctx, size, Modifiers::NONE, Vec::new());
        let mut text = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut text);
        }
        text
    }

    fn says(text: &[String], needle: &str) -> bool {
        text.iter().any(|t| t.contains(needle))
    }

    fn rail_width(ctx: &egui::Context) -> f32 {
        egui::containers::panel::PanelState::load(ctx, egui::Id::new("sb-rail"))
            .expect("the sidebar was drawn")
            .rect
            .width()
    }

    fn focused(ctx: &egui::Context, id: egui::Id) -> bool {
        ctx.memory(|m| m.has_focus(id))
    }

    // -- groups, folding and where the fold is kept ---------------------------

    #[test]
    fn the_sidebar_is_dashboard_then_the_groups_then_settings() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines());
        let model = app.sidebar_model();
        let rows: Vec<Section> = model.rows().map(|r| r.section).collect();
        let mut expected = vec![
            Section::Dashboard,
            Section::Jobs,
            Section::Destinations,
            Section::Restore,
            Section::Activity,
        ];
        // Without the two Snapshots rows: nothing makes a snapshot of a
        // container or a distribution yet, and a row to an empty page is a
        // dead end.
        expected.extend(ContainersPage::LISTED.iter().map(|p| Section::Containers(*p)));
        if sections::WSL_PLATFORM {
            expected.extend(WslPage::LISTED.iter().map(|p| Section::Wsl(*p)));
        }
        expected.extend([Section::Git, Section::Credentials]);
        assert_eq!(rows, expected, "the rows, top to bottom");
        assert_eq!(model.settings.section, Section::Settings, "Settings is pinned, not listed");

        // Storage providers is a tab now, and About a page of Settings.
        let text = painted(&mut app, &ctx, WIDE);
        for header in ["BACKUP", "CONTAINERS", "DEVELOPER"] {
            assert!(says(&text, header), "no {header} header was drawn");
        }
        assert!(!says(&text, "Storage providers"), "Storage providers is no longer a sidebar row");
        assert!(!text.iter().any(|t| t == "About"), "About is no longer a sidebar row");
    }

    #[test]
    fn a_folded_group_is_still_folded_in_the_next_window() {
        let scratch = Scratch::new();
        let (mut app, ctx, _handler) = seeded_app();
        app.sections = sections::Store::open_at(scratch.0.clone());
        assert!(app.sidebar_model().shows(Section::Git));

        app.toggle_group(Group::Developer);
        frame(&mut app, &ctx, WIDE);
        assert!(!app.sidebar_model().shows(Section::Git), "a folded group draws no rows");
        assert!(
            app.sidebar_model().header(Group::Developer).is_some_and(|h| h.folded),
            "and keeps its header"
        );
        assert!(
            scratch.0.join(sections::FILE_NAME).is_file(),
            "the fold is written beside the theme"
        );

        // Another window, opened on the same per-user folder.
        let (mut again, ctx, _handler) = seeded_app();
        again.sections = sections::Store::open_at(scratch.0.clone());
        frame(&mut again, &ctx, WIDE);
        assert!(again.sections.prefs.is_folded(Group::Developer));
        assert!(!again.sidebar_model().shows(Section::Git));
        assert!(again.sidebar_model().shows(Section::Jobs), "only that group");
    }

    #[test]
    fn going_into_a_folded_group_unfolds_it() {
        let (mut app, ctx, _handler) = seeded_app();
        app.toggle_group(Group::Developer);
        frame(&mut app, &ctx, WIDE);
        app.go(Route::Git);
        frame(&mut app, &ctx, WIDE);
        assert!(!app.sections.prefs.is_folded(Group::Developer));
        assert!(app.sidebar_model().shows(Section::Git));
    }

    #[test]
    fn a_window_with_no_home_remembers_a_fold_and_writes_nothing() {
        let (mut app, ctx, _handler) = seeded_app();
        app.toggle_group(Group::Backup);
        frame(&mut app, &ctx, WIDE);
        assert!(app.sections.prefs.is_folded(Group::Backup));
        // `seeded_app` has no paths: there is nowhere for it to have written.
        assert!(app.paths.is_none());
    }

    // -- which groups there are (§2.5) -----------------------------------------

    #[test]
    fn the_optional_groups_follow_what_was_found_unless_told_otherwise() {
        let (mut app, ctx, _handler) = seeded_app();
        let containers = Section::Containers(ContainersPage::Containers);
        let distributions = Section::Wsl(WslPage::Distributions);

        // The real window today: nothing has been looked for, so nothing shows.
        assert!(!app.sidebar_model().shows(containers));
        assert!(!app.sidebar_model().shows(distributions));
        let text = painted(&mut app, &ctx, WIDE);
        assert!(!says(&text, "CONTAINERS") && !says(&text, "WSL"));

        app.show_machine(fixtures::engines());
        assert!(app.sidebar_model().shows(containers));
        assert_eq!(app.sidebar_model().shows(distributions), sections::WSL_PLATFORM);

        app.sections.prefs.show_containers = Visibility::Never;
        app.sections.prefs.show_wsl = Visibility::Never;
        assert!(!app.sidebar_model().shows(containers));
        assert!(!app.sidebar_model().shows(distributions));
        frame(&mut app, &ctx, WIDE);

        // Asked for with nothing there: the group, and the honest empty state.
        app.show_machine(gui::engines::Engines::frozen());
        app.sections.prefs.show_containers = Visibility::Always;
        app.sections.prefs.show_wsl = Visibility::Always;
        assert!(app.sidebar_model().shows(containers));
        assert_eq!(
            app.sidebar_model().shows(distributions),
            sections::WSL_PLATFORM,
            "WSL exists on Windows only, whatever the setting says"
        );
        app.go(Route::Containers(ContainersPage::Containers));
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, words::state::NO_ENGINE_TITLE), "{text:?}");
        for page in ContainersPage::ALL {
            app.go(Route::Containers(page));
            let text = painted(&mut app, &ctx, WIDE);
            assert!(
                !text.iter().any(|t| t.to_lowercase().contains("not wired")),
                "{page:?} must describe the machine, not the program"
            );
        }
    }

    #[test]
    fn an_engine_that_is_off_says_so_in_the_header_the_card_and_the_screen() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines_off());
        app.go(Route::Containers(ContainersPage::Containers));
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, words::nav::CHIP_OFF), "the header chip: {text:?}");
        assert!(says(&text, words::engine::NOT_RUNNING), "the engine card: {text:?}");
        let model = app.sidebar_model();
        let row = model.rows().find(|r| r.section == Section::Containers(ContainersPage::Images));
        assert!(
            matches!(row.map(|r| &r.trailing), Some(sections::Trailing::Nothing)),
            "a count nobody can vouch for is not shown"
        );
    }

    #[test]
    fn a_shortcut_to_a_hidden_group_opens_the_setting_that_would_show_it() {
        let (mut app, ctx, _handler) = seeded_app();
        frame(&mut app, &ctx, WIDE);
        frame_with(
            &mut app,
            &ctx,
            WIDE,
            Modifiers::COMMAND,
            vec![press(Key::Num6, Modifiers::COMMAND)],
        );
        assert_eq!(app.nav.current(), &Route::Settings(SettingsSection::Containers));
        assert_eq!(app.screens.settings.reveal, Some(SettingsAnchor::ShowContainers));

        app.show_machine(fixtures::engines());
        frame_with(
            &mut app,
            &ctx,
            WIDE,
            Modifiers::COMMAND,
            vec![press(Key::Num6, Modifiers::COMMAND)],
        );
        assert_eq!(app.nav.current(), &Route::Containers(ContainersPage::Containers));
    }

    // -- old names, new places (§2.2) ------------------------------------------

    #[test]
    fn the_old_route_names_still_open_something() {
        use gui::nav::route_named;
        let opens =
            |name: &str| route_named(name).unwrap_or_else(|| panic!("{name} opens nothing"));

        let (providers, _) = opens("providers");
        assert_eq!(providers, Route::Providers);
        assert_eq!(providers.section(), Section::Destinations, "a tab of Destinations");

        assert_eq!(opens("about"), (Route::Settings(SettingsSection::About), None));
        assert_eq!(opens("security").0, Route::Settings(SettingsSection::Security));
        assert_eq!(opens("kopia").0, Route::Settings(SettingsSection::Kopia));
        assert_eq!(opens("service").0, Route::Settings(SettingsSection::Service));
        // Pages that became cards land on the card.
        assert_eq!(
            opens("scheduling"),
            (Route::Settings(SettingsSection::General), Some(SettingsAnchor::Scheduling))
        );
        assert_eq!(
            opens("remote"),
            (Route::Settings(SettingsSection::Advanced), Some(SettingsAnchor::Remote))
        );
        assert_eq!(
            opens("reset"),
            (Route::Settings(SettingsSection::Advanced), Some(SettingsAnchor::Reset))
        );
        for name in
            ["dashboard", "jobs", "destinations", "restore", "activity", "git", "credentials"]
        {
            opens(name);
        }
        assert!(route_named("nonsense").is_none());
    }

    #[test]
    fn storage_providers_is_a_tab_of_destinations_and_not_a_step_back() {
        let (mut app, ctx, _handler) = seeded_app();
        app.go(Route::Jobs);
        app.go(Route::Providers);
        let text = painted(&mut app, &ctx, WIDE);
        assert!(
            says(&text, words::nav::TAB_PROVIDERS) && says(&text, words::nav::TAB_DESTINATIONS)
        );
        assert_eq!(app.nav.current().section(), Section::Destinations);

        // What a tab does: replace, so Back leaves the screen.
        app.nav.replace(Route::Destinations);
        frame(&mut app, &ctx, WIDE);
        app.go_back();
        assert_eq!(app.nav.current(), &Route::Jobs);
    }

    // -- every setting has a home (§10.1) --------------------------------------

    #[test]
    fn settings_has_twelve_categories_in_four_groups() {
        assert_eq!(SettingsSection::ALL.len(), 12);
        let mut groups: Vec<_> = SettingsSection::ALL.iter().map(|s| s.group()).collect();
        groups.dedup();
        assert_eq!(groups.len(), 4, "four runs of categories, in order");
        assert_eq!(SettingsSection::ALL.last(), Some(&SettingsSection::About));

        let (mut app, ctx, _handler) = seeded_app();
        app.go(Route::Settings(SettingsSection::General));
        let text = painted(&mut app, &ctx, WIDE);
        for section in SettingsSection::ALL {
            assert!(says(&text, section.title()), "the sub-navigation has no {:?}", section);
        }
    }

    /// Every setting the old screen had, and the category it lives in now.
    /// The window is tall enough that nothing is below the fold.
    #[test]
    fn every_setting_the_old_screen_had_is_in_its_new_category() {
        use SettingsSection::*;
        let homes: Vec<(SettingsSection, Vec<&str>)> = vec![
            (
                General,
                vec![
                    old::MACHINE_LABEL,
                    old::OS,
                    old::ARCH,
                    old::AUTOSTART,
                    old::START_MINIMISED,
                    old::PARALLEL,
                    old::CATCHUP,
                    old::WAKE,
                    old::BATTERY,
                    old::METERED,
                    old::PAUSE_TITLE,
                    old::UPCOMING,
                    old::QUIT,
                ],
            ),
            (
                Notifications,
                vec![
                    old::NOTIF_ENABLED,
                    old::NOTIF_ON_FAILURE,
                    old::NOTIF_ON_SUCCESS,
                    old::NOTIF_STALE,
                    old::NOTIF_DEDUPE,
                    words::settings::NOTIF_TRY,
                    old::DISK_TITLE,
                    old::DISK_WATCH,
                    old::DISK_WARN,
                    old::DISK_CRITICAL,
                ],
            ),
            (Updates, vec![words::settings::CARD_VERSION, words::settings::RELEASES]),
            (
                Security,
                vec![
                    words::vault::AUTOLOCK,
                    words::vault::PASSKEYS,
                    words::vault::PASSPHRASE,
                    words::vault::KEYS,
                    words::vault::BACKUPS,
                    words::vault::RESET,
                ],
            ),
            (
                Bandwidth,
                vec![old::BW_UPLOAD, old::BW_DOWNLOAD, old::BW_WINDOW, old::BW_PER_DESTINATION],
            ),
            (Kopia, vec![old::KOPIA_AUTO, old::KOPIA_SPECIFIC]),
            (
                Terminal,
                vec![
                    words::terminal::SHELL,
                    words::terminal::FONT,
                    words::terminal::COPY_ON_SELECT,
                    words::terminal::CONFIRM_PASTE,
                ],
            ),
            (Service, vec![old::SERVICE, old::SERVICE_PURPOSE]),
            (
                Advanced,
                vec![
                    old::ADV_LOG_LEVEL,
                    old::ADV_LOG_DAYS,
                    old::ADV_LOCATIONS,
                    old::ADV_DOCTOR,
                    old::ADV_BUNDLE,
                    old::ADV_CLEAR_CACHE,
                    words::settings::REMOTE_CLI,
                    old::RESET_SETTINGS,
                    old::RESET_ALL,
                ],
            ),
        ];

        let (mut app, ctx, _handler) = seeded_app();
        let tall = egui::vec2(1400.0, 6000.0);
        let mut pages: Vec<(SettingsSection, Vec<String>)> = Vec::new();
        for section in SettingsSection::ALL {
            app.go(Route::Settings(section));
            pages.push((section, painted(&mut app, &ctx, tall)));
        }
        let mut missing = Vec::new();
        for (home, labels) in &homes {
            let text = &pages.iter().find(|(s, _)| s == home).expect("every category").1;
            for label in labels {
                if !says(text, label) {
                    let elsewhere: Vec<_> =
                        pages.iter().filter(|(_, t)| says(t, label)).map(|(s, _)| *s).collect();
                    missing.push(format!("{label:?} is not on {home:?} (found on {elsewhere:?})"));
                }
            }
        }
        assert!(missing.is_empty(), "{}", missing.join("\n"));

        // And the two pages built against the view-model.
        app.show_machine(fixtures::engines());
        app.go(Route::Settings(Containers));
        let text = painted(&mut app, &ctx, tall);
        for label in [
            words::containers::SHOW,
            words::containers::FOLLOW,
            words::containers::MODE,
            words::containers::CARD_STAGING,
        ] {
            assert!(says(&text, label), "Containers & WSL has no {label:?}");
        }
        assert_eq!(
            says(&text, words::containers::SHOW_WSL),
            cfg!(windows),
            "the WSL card is drawn on Windows and nowhere else"
        );
    }

    #[test]
    fn a_page_that_became_a_card_is_marked_once_and_then_left_alone() {
        let (mut app, ctx, _handler) = seeded_app();
        app.go_setting(SettingsAnchor::Remote);
        assert_eq!(app.nav.current(), &Route::Settings(SettingsSection::Advanced));
        frame(&mut app, &ctx, WIDE);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.screens.settings.reveal, Some(SettingsAnchor::Remote));
        // Another category: the mark does not follow.
        app.go(Route::Settings(SettingsSection::General));
        frame(&mut app, &ctx, WIDE);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.screens.settings.reveal, None);
    }

    #[test]
    fn changing_category_is_not_a_step_in_the_history() {
        let (mut app, ctx, _handler) = seeded_app();
        app.go(Route::Jobs);
        app.go(Route::Settings(SettingsSection::General));
        frame(&mut app, &ctx, WIDE);
        // The sub-navigation, driven as the keyboard drives it.
        let id = gui::components::Subnav::item_id("settings", 1);
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&mut app, &ctx, WIDE);
        key(&mut app, &ctx, Key::Enter);
        assert_eq!(app.nav.current(), &Route::Settings(SettingsSection::Appearance));
        app.go_back();
        assert_eq!(app.nav.current(), &Route::Jobs, "Back leaves Settings in one step");
    }

    // -- the keyboard (§15.2) --------------------------------------------------

    #[test]
    fn the_arrows_walk_the_sidebar_and_fold_its_groups() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines());
        frame(&mut app, &ctx, WIDE);
        ctx.memory_mut(|m| m.request_focus(sidebar::row_id(Section::Dashboard)));
        frame(&mut app, &ctx, WIDE);
        assert!(focused(&ctx, sidebar::row_id(Section::Dashboard)));

        key(&mut app, &ctx, Key::ArrowDown);
        assert!(focused(&ctx, sidebar::header_id(Group::Backup)), "Down reaches the header");
        key(&mut app, &ctx, Key::ArrowDown);
        assert!(focused(&ctx, sidebar::row_id(Section::Jobs)));
        key(&mut app, &ctx, Key::ArrowUp);
        assert!(focused(&ctx, sidebar::header_id(Group::Backup)));

        key(&mut app, &ctx, Key::ArrowLeft);
        assert!(app.sections.prefs.is_folded(Group::Backup), "Left folds");
        assert!(focused(&ctx, sidebar::header_id(Group::Backup)), "and the focus stays put");
        key(&mut app, &ctx, Key::ArrowDown);
        assert!(
            focused(&ctx, sidebar::header_id(Group::Containers)),
            "a folded group's rows are not stops"
        );
        key(&mut app, &ctx, Key::ArrowUp);
        key(&mut app, &ctx, Key::ArrowRight);
        assert!(!app.sections.prefs.is_folded(Group::Backup), "Right unfolds");

        key(&mut app, &ctx, Key::End);
        assert!(focused(&ctx, sidebar::row_id(Section::Settings)));
        key(&mut app, &ctx, Key::ArrowDown);
        assert!(focused(&ctx, sidebar::row_id(Section::Settings)), "Down stops at the end");
        key(&mut app, &ctx, Key::Home);
        assert!(focused(&ctx, sidebar::row_id(Section::Dashboard)));

        // Enter opens a row and toggles a header.
        key(&mut app, &ctx, Key::ArrowDown);
        key(&mut app, &ctx, Key::Enter);
        assert!(app.sections.prefs.is_folded(Group::Backup), "Enter on a header folds it");
        key(&mut app, &ctx, Key::Enter);
        assert!(!app.sections.prefs.is_folded(Group::Backup));
        key(&mut app, &ctx, Key::ArrowDown);
        key(&mut app, &ctx, Key::Enter);
        assert_eq!(app.nav.current(), &Route::Jobs, "Enter on a row opens it");
    }

    #[test]
    fn back_and_forward_have_keys() {
        let (mut app, ctx, _handler) = seeded_app();
        app.go(Route::Jobs);
        app.go(Route::Activity);
        frame(&mut app, &ctx, WIDE);
        frame_with(
            &mut app,
            &ctx,
            WIDE,
            Modifiers::ALT,
            vec![press(Key::ArrowLeft, Modifiers::ALT)],
        );
        assert_eq!(app.nav.current(), &Route::Jobs);
        frame_with(
            &mut app,
            &ctx,
            WIDE,
            Modifiers::ALT,
            vec![press(Key::ArrowRight, Modifiers::ALT)],
        );
        assert_eq!(app.nav.current(), &Route::Activity);
    }

    // -- a narrow window (§3.6) ------------------------------------------------

    #[test]
    fn a_narrow_window_has_a_strip_of_icons_and_ctrl_b_overrides_the_width() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines());
        app.go(Route::Jobs);
        let narrow = egui::vec2(1000.0, 700.0);

        let text = painted(&mut app, &ctx, WIDE);
        assert_eq!(rail_width(&ctx), gui::theme::size::RAIL);
        assert!(says(&text, "BACKUP") && text.iter().any(|t| t == "Restore"));

        let text = painted(&mut app, &ctx, narrow);
        assert!(app.sidebar_collapsed(narrow.x));
        assert_eq!(rail_width(&ctx), gui::theme::size::RAIL_COLLAPSED);
        assert!(!says(&text, "BACKUP"), "headers become hairlines: {text:?}");
        assert!(!text.iter().any(|t| t == "Restore"), "and labels move into tooltips");
        // Still every row: the strip is the same list.
        assert!(app.sidebar_model().shows(Section::Containers(ContainersPage::Volumes)));

        // Ctrl+B, at a width where the sidebar would be open.
        frame_with(
            &mut app,
            &ctx,
            WIDE,
            Modifiers::COMMAND,
            vec![press(Key::B, Modifiers::COMMAND)],
        );
        frame(&mut app, &ctx, WIDE);
        assert!(app.sidebar_collapsed(WIDE.x));
        assert_eq!(rail_width(&ctx), gui::theme::size::RAIL_COLLAPSED);
        frame_with(
            &mut app,
            &ctx,
            WIDE,
            Modifiers::COMMAND,
            vec![press(Key::B, Modifiers::COMMAND)],
        );
        assert!(!app.sidebar_collapsed(WIDE.x));
        assert_eq!(app.sections.prefs.sidebar_collapsed, None, "back to following the window");
    }

    #[test]
    fn the_new_screens_fit_every_supported_width() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines());
        let mut routes: Vec<Route> =
            SettingsSection::ALL.iter().map(|s| Route::Settings(*s)).collect();
        routes.push(Route::Containers(ContainersPage::Containers));
        routes.push(Route::Wsl(WslPage::Distributions));
        routes.push(Route::Providers);
        for size in [egui::vec2(900.0, 600.0), egui::vec2(1100.0, 720.0), egui::vec2(1600.0, 900.0)]
        {
            for route in &routes {
                app.go(route.clone());
                frame(&mut app, &ctx, size);
                let widest = widest_x(&mut app, &ctx, size);
                assert!(widest <= size.x + 0.5, "{route:?} at {}px draws out to {widest}", size.x);
            }
        }
    }

    // -- and it comes to rest ---------------------------------------------------

    #[test]
    fn the_sidebar_and_the_settings_pages_come_to_rest() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines());
        if let Some(s) = &mut app.data.snapshot {
            s.active_runs.clear();
        }
        app.toasts.clear();
        let mut routes: Vec<Route> =
            SettingsSection::ALL.iter().map(|s| Route::Settings(*s)).collect();
        routes.push(Route::Containers(ContainersPage::Containers));
        for route in routes {
            app.go(route.clone());
            app.toggle_group(Group::Developer);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut quiet = 0;
            while quiet < 5 && std::time::Instant::now() < deadline {
                let output = frame_with(&mut app, &ctx, WIDE, Modifiers::NONE, Vec::new());
                let idle = output
                    .viewport_output
                    .values()
                    .all(|v| v.repaint_delay >= std::time::Duration::from_secs(1));
                if idle {
                    quiet += 1;
                } else {
                    quiet = 0;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            assert!(quiet >= 5, "{route:?} keeps asking for repaints");
        }
    }
}

/// The components the job editor and the choosers are built on next, driven
/// with nothing of Settings in sight.
mod shared_components {
    use super::*;
    use egui::{Event, Key, Modifiers};
    use gui::components::{self, Subnav, SubnavItem};
    use gui::icons::Icon;

    const SIZE: egui::Vec2 = egui::vec2(900.0, 600.0);

    /// One frame of a two-line sub-navigation, as the job editor will use
    /// it; returns what was picked.
    fn subnav_frame(ctx: &egui::Context, selected: usize, events: Vec<Event>) -> Option<usize> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            events,
            ..Default::default()
        };
        let mut picked = None;
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    picked = Subnav::new("job-editor")
                        .group("Job")
                        .item(SubnavItem::new("Sources").icon(Icon::Folder).value("3 folders"))
                        .item(
                            SubnavItem::new("Schedule")
                                .icon(Icon::Clock)
                                .value("Daily at 02:00")
                                .dirty(true),
                        )
                        .group("After")
                        .item(SubnavItem::new("Retention").icon(Icon::History).count("7"))
                        .show(ui, selected);
                });
            });
        });
        picked
    }

    fn press(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn the_sub_navigation_reports_what_was_picked_and_knows_nothing_else() {
        // The window's context, for its fonts and theme; nothing of the
        // window is drawn.
        let (_app, ctx, _handler) = seeded_app();
        let id = |index| Subnav::item_id("job-editor", index);

        assert_eq!(subnav_frame(&ctx, 0, Vec::new()), None, "drawing picks nothing");
        ctx.memory_mut(|m| m.request_focus(id(0)));
        subnav_frame(&ctx, 0, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(id(0))));

        // Down crosses the header between the second and third items:
        // headers are not items and are not stops.
        subnav_frame(&ctx, 0, vec![press(Key::ArrowDown)]);
        subnav_frame(&ctx, 0, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(id(1))));
        subnav_frame(&ctx, 0, vec![press(Key::End)]);
        subnav_frame(&ctx, 0, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(id(2))), "End reaches the last item");
        subnav_frame(&ctx, 0, vec![press(Key::Home)]);
        subnav_frame(&ctx, 0, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(id(0))));

        subnav_frame(&ctx, 0, vec![press(Key::ArrowDown)]);
        subnav_frame(&ctx, 0, Vec::new());
        assert_eq!(
            subnav_frame(&ctx, 0, vec![press(Key::Enter)]),
            Some(1),
            "Enter picks the focused item, and the caller decides what that means"
        );
        // Picking the one already selected is not reported as a change.
        ctx.memory_mut(|m| m.request_focus(id(0)));
        subnav_frame(&ctx, 0, Vec::new());
        assert_eq!(subnav_frame(&ctx, 0, vec![press(Key::Enter)]), None);
    }

    #[test]
    fn tabs_report_the_tab_that_was_chosen() {
        let (_app, ctx, _handler) = seeded_app();
        let run = |events: Vec<Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
                events,
                ..Default::default()
            };
            let mut picked = None;
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    picked = components::tabs(
                        ui,
                        "chooser",
                        &[("Folders", Some(3)), ("Containers", None), ("WSL", Some(2))],
                        0,
                    );
                });
            });
            picked
        };
        assert_eq!(run(Vec::new()), None);
        ctx.memory_mut(|m| m.request_focus(components::tab_id("chooser", 2)));
        run(Vec::new());
        assert_eq!(run(vec![press(Key::Enter)]), Some(2));
        // The one that is already showing is not a change.
        ctx.memory_mut(|m| m.request_focus(components::tab_id("chooser", 0)));
        run(Vec::new());
        assert_eq!(run(vec![press(Key::Enter)]), None);
    }
}

/// The two choosers and the job editor with its sections
/// (`design/redesign/sections/SECTIONS_SPEC.md` §11, §12 and §15.4).
mod choosers_and_the_job_editor {
    use super::*;
    use egui::{Event, Key, Modifiers};
    use gui::copy;
    use gui::copy_choosers::{job as job_words, new_destination as dest_words, new_job as words};
    use gui::nav::{Route, SettingsSection};
    use gui::screens::job_editor;
    use gui::screens::new_destination::{self, Kind as DestKind};
    use gui::screens::new_job::{self, Continues, Kind, Offer, Template};
    use superbackup_core::model::{DestinationKind, S3Flavour, Schedule};

    const WIDE: egui::Vec2 = egui::vec2(1280.0, 800.0);
    /// Tall enough that no section of the editor has anything scrolled away.
    const TALL: egui::Vec2 = egui::vec2(1280.0, 4200.0);

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn frame_with(
        app: &mut App,
        ctx: &egui::Context,
        size: egui::Vec2,
        modifiers: Modifiers,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            modifiers,
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.frame(ctx))
    }

    /// One key with its modifiers, then a frame for what it did to be drawn.
    fn key(app: &mut App, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
        frame_with(app, ctx, WIDE, modifiers, vec![press(key, modifiers)]);
        frame(app, ctx, WIDE);
    }

    fn collect(shape: &egui::Shape, into: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                into.push((text.galley.text().to_string(), text.visual_bounding_rect()))
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, into)),
            _ => {}
        }
    }

    /// Every piece of text the window painted, and where.
    fn placed(app: &mut App, ctx: &egui::Context, size: egui::Vec2) -> Vec<(String, egui::Rect)> {
        frame(app, ctx, size);
        frame(app, ctx, size);
        let output = frame_with(app, ctx, size, Modifiers::NONE, Vec::new());
        let mut text = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut text);
        }
        text
    }

    fn painted(app: &mut App, ctx: &egui::Context, size: egui::Vec2) -> Vec<String> {
        placed(app, ctx, size).into_iter().map(|(text, _)| text).collect()
    }

    fn says(text: &[String], needle: &str) -> bool {
        text.iter().any(|t| t.contains(needle))
    }

    /// Click the first thing on screen whose text is exactly `label`, as a
    /// mouse would: move, press, release, each in its own frame.
    fn click(app: &mut App, ctx: &egui::Context, size: egui::Vec2, label: &str) {
        let at = placed(app, ctx, size)
            .into_iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("nothing on screen says {label:?}"))
            .1
            .center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame_with(app, ctx, size, Modifiers::NONE, vec![Event::PointerMoved(at)]);
        frame_with(app, ctx, size, Modifiers::NONE, vec![button(true)]);
        frame_with(app, ctx, size, Modifiers::NONE, vec![button(false)]);
        frame(app, ctx, size);
    }

    fn open_job(app: &mut App, ctx: &egui::Context) {
        app.go(Route::JobEditor(fixtures::JOB_DEV));
        frame(app, ctx, WIDE);
        frame(app, ctx, WIDE);
        assert!(app.screens.job_editor.draft.is_some(), "the editor loaded the job");
        assert!(!app.screens.job_editor.dirty(), "and a job just opened has no changes");
    }

    fn rename(app: &mut App, name: &str) {
        app.screens.job_editor.draft.as_mut().expect("a job is open").name = name.to_string();
    }

    // -- S15: every way in ------------------------------------------------------

    #[test]
    fn ctrl_n_opens_the_chooser_from_anywhere() {
        for from in [Route::Dashboard, Route::Activity, Route::Settings(SettingsSection::General)] {
            let (mut app, ctx, _handler) = seeded_app();
            app.go(from.clone());
            frame(&mut app, &ctx, WIDE);
            key(&mut app, &ctx, Key::N, Modifiers::COMMAND);
            assert_eq!(*app.nav.current(), Route::NewJob, "Ctrl+N from {from:?}");
            assert!(app.modal.is_none(), "it is a page, not a dialog");
        }
    }

    #[test]
    fn every_new_job_control_opens_the_chooser() {
        // The Jobs list: its header button.
        let (mut app, ctx, _handler) = seeded_app();
        app.go(Route::Jobs);
        click(&mut app, &ctx, WIDE, copy::jobs::NEW);
        assert_eq!(*app.nav.current(), Route::NewJob, "Jobs › New job");

        // The dashboard: the button over its list of jobs.
        let (mut app, ctx, _handler) = seeded_app();
        if let Some(s) = &mut app.data.snapshot {
            s.active_runs.clear();
        }
        app.go(Route::Dashboard);
        click(&mut app, &ctx, TALL, copy::dash::JOBS_NEW);
        assert_eq!(*app.nav.current(), Route::NewJob, "Dashboard › New job…");

        // With no jobs at all, both screens offer the first one.
        for from in [Route::Jobs, Route::Dashboard] {
            let (mut app, ctx, _handler) = seeded_app();
            app.data.jobs.clear();
            app.go(from.clone());
            click(&mut app, &ctx, WIDE, copy::empty::JOBS.primary.expect("an action"));
            assert_eq!(*app.nav.current(), Route::NewJob, "the empty {from:?}");
        }
    }

    /// The controls a click cannot reach in a test — the dashboard's menu —
    /// and anything added later: nothing in the interface may start a job any
    /// other way, and the dialog that used to do it is gone.
    #[test]
    fn nothing_starts_a_job_except_through_the_chooser() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("gui");
        let mut openers = 0;
        visit(&root, &mut |path, source| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            assert!(
                !source.contains("Modal::Wizard") && !source.contains("WizardState"),
                "{name} still knows the job wizard"
            );
            if name != "new_job.rs" {
                assert!(
                    !source.contains("self.begin_job_draft("),
                    "{name} opens the editor on a new job without the chooser"
                );
                openers += source.matches("self.begin_new_job()").count();
            }
        });
        // Ctrl+N, three on the dashboard, two on Jobs.
        assert!(openers >= 6, "only {openers} controls open the chooser");
    }

    // -- S15: what is offered, and where each kind leads -------------------------

    #[test]
    fn the_container_and_wsl_kinds_are_offered_only_when_something_was_found() {
        let (mut app, ctx, _handler) = seeded_app();
        app.begin_new_job();
        let text = painted(&mut app, &ctx, TALL);
        assert_eq!(app.new_job_choices(), vec![Kind::Folders, Kind::DevWorkspace]);
        assert!(says(&text, words::HEADING));
        assert!(says(&text, Kind::Folders.title()) && says(&text, Kind::DevWorkspace.title()));
        assert!(!says(&text, Kind::DockerContainers.title()), "no engine, no Docker cards");
        assert!(!says(&text, Kind::WslDistribution.title()), "no WSL, no WSL card");
        // The last tile says why, and where to change it.
        assert!(says(&text, words::NOT_LISTED));

        app.show_machine(fixtures::engines());
        let text = painted(&mut app, &ctx, TALL);
        for kind in [Kind::DockerContainers, Kind::DockerVolumes] {
            assert!(says(&text, kind.title()), "{kind:?} is drawn");
            assert!(app.new_job_offer(kind).ready());
        }
        assert!(says(&text, &words::containers_found(6, 5)));
        assert!(says(&text, &words::volumes_found(10)));
        assert_eq!(
            app.new_job_offer(Kind::WslDistribution).ready(),
            gui::sections::WSL_PLATFORM,
            "WSL is a Windows thing"
        );
        assert!(says(&text, words::NOT_LISTED), "and the tile is still last");
    }

    #[test]
    fn an_engine_that_is_off_keeps_its_cards_and_says_why_they_cannot_be_chosen() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines_off());
        app.begin_new_job();
        let text = painted(&mut app, &ctx, TALL);
        assert!(says(&text, Kind::DockerContainers.title()));
        let offer = app.new_job_offer(Kind::DockerContainers);
        let Offer::Off(why) = &offer else { panic!("an engine that is off: {offer:?}") };
        assert!(says(&text, why), "the card says {why:?}");
        assert!(!app.new_job_choices().contains(&Kind::DockerContainers));

        // Chosen by some other road, it is not kept and does not continue.
        app.screens.new_job.selected = Kind::DockerContainers;
        app.new_job_continue();
        assert_eq!(*app.nav.current(), Route::NewJob);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.screens.new_job.selected, Kind::Folders);
    }

    #[test]
    fn each_kind_continues_to_the_right_place() {
        // Folders: the editor, on a job with nothing in it but a schedule.
        let (mut app, ctx, _handler) = seeded_app();
        app.begin_new_job();
        frame(&mut app, &ctx, WIDE);
        app.new_job_continue();
        assert_eq!(*app.nav.current(), Route::JobDraft);
        let state = &app.screens.job_editor;
        let draft = state.draft.as_ref().expect("a draft");
        assert!(state.creating && state.template == Some(Template::Blank));
        assert!(draft.sources.is_empty() && draft.destination_ids.is_empty());
        assert_eq!(draft.schedule, Schedule::default(), "a job made here runs on its own");
        assert_eq!(state.tab, job_editor::SOURCES);

        // Dev workspace: the folder that was found, and the developer presets.
        let (mut app, ctx, _handler) = seeded_app();
        let workspace = std::env::temp_dir().join("sb-test-workspace-that-is-not-read");
        app.screens.new_job.machine = Some(new_job::Machine { workspace: Some(workspace.clone()) });
        app.begin_new_job();
        frame(&mut app, &ctx, WIDE);
        app.screens.new_job.selected = Kind::DevWorkspace;
        app.new_job_continue();
        assert_eq!(*app.nav.current(), Route::JobDraft);
        let draft = app.screens.job_editor.draft.as_ref().expect("a draft");
        assert_eq!(app.screens.job_editor.template, Some(Template::Development));
        assert_eq!(draft.sources.len(), 1);
        assert_eq!(draft.sources[0].path, workspace);
        assert!(!draft.exclusions.presets.is_empty(), "what can be rebuilt is left out");

        // Containers, volumes and WSL: the sheet that makes a job of them,
        // opened over this page — never the folder editor, and nothing made.
        use gui::screens::backup;
        let leads = [
            (Kind::DockerContainers, backup::Kind::Containers),
            (Kind::DockerVolumes, backup::Kind::Volumes),
            (Kind::WslDistribution, backup::Kind::Wsl),
        ];
        for (kind, sheet) in leads {
            assert_eq!(new_job::continues_to(kind), Continues::Sheet(sheet));
            let (mut app, ctx, handler) = seeded_app();
            app.show_machine(fixtures::engines());
            app.begin_new_job();
            frame(&mut app, &ctx, WIDE);
            if !app.new_job_offer(kind).ready() {
                continue; // WSL off Windows.
            }
            app.screens.new_job.selected = kind;
            app.new_job_continue();
            assert_eq!(*app.nav.current(), Route::NewJob, "{kind:?}: the sheet is over the page");
            let open = app.screens.backup.sheet.as_ref().expect("a sheet is open");
            assert_eq!(open.kind, sheet, "{kind:?}");
            assert!(app.screens.job_editor.draft.is_none(), "{kind:?} opened no editor");
            frame(&mut app, &ctx, WIDE);
            frame(&mut app, &ctx, WIDE);
            assert_eq!(handler.calls("job.create"), 0, "{kind:?} made no job by being opened");
        }
    }

    #[test]
    fn the_chooser_answers_to_the_keyboard() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines());
        app.begin_new_job();
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.screens.new_job.selected, Kind::Folders);

        // Alt+1…n pick a card, in the order they are drawn.
        key(&mut app, &ctx, Key::Num2, Modifiers::ALT);
        assert_eq!(app.screens.new_job.selected, Kind::DevWorkspace);
        key(&mut app, &ctx, Key::Num3, Modifiers::ALT);
        assert_eq!(app.screens.new_job.selected, Kind::DockerContainers);
        key(&mut app, &ctx, Key::Num1, Modifiers::ALT);
        assert_eq!(app.screens.new_job.selected, Kind::Folders);
        assert_eq!(*app.nav.current(), Route::NewJob, "picking is not continuing");

        // Esc cancels.
        key(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert_eq!(*app.nav.current(), Route::Jobs);

        // Enter is the primary button…
        app.begin_new_job();
        frame(&mut app, &ctx, WIDE);
        key(&mut app, &ctx, Key::Enter, Modifiers::NONE);
        assert_eq!(*app.nav.current(), Route::JobDraft);
        // …and Esc there does not throw the new job away unasked.
        app.new_job_cancel();
        frame(&mut app, &ctx, WIDE);

        // Ctrl+Enter continues from anywhere on the page.
        let (mut app, ctx, _handler) = seeded_app();
        app.begin_new_job();
        frame(&mut app, &ctx, WIDE);
        key(&mut app, &ctx, Key::Num2, Modifiers::ALT);
        key(&mut app, &ctx, Key::Enter, Modifiers::COMMAND);
        assert_eq!(*app.nav.current(), Route::JobDraft);
        assert_eq!(app.screens.job_editor.template, Some(Template::Development));
    }

    #[test]
    fn nothing_on_the_choosers_apologises_for_being_unfinished() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines());
        for route in [Route::NewJob, Route::NewDestination] {
            app.go(route.clone());
            for kind in Kind::ALL {
                app.screens.new_job.selected = kind;
                let text = painted(&mut app, &ctx, TALL).join("\n").to_lowercase();
                for phrase in ["not wired", "coming soon", "not implemented", "todo", "placeholder"]
                {
                    assert!(!text.contains(phrase), "{route:?} with {kind:?} says {phrase:?}");
                }
            }
        }
    }

    // -- S16: the sections, their value lines and their marks ---------------------

    #[test]
    fn the_editor_lists_six_sections_each_with_what_it_holds() {
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        let text = painted(&mut app, &ctx, WIDE);
        let values = app.screens.job_editor.values(&app.data);
        for (name, value) in job_editor::SECTIONS.iter().zip(&values) {
            assert!(says(&text, name), "the section {name}");
            assert!(!value.is_empty() && says(&text, value), "{name} says {value:?}");
        }
        assert_eq!(values[job_editor::SOURCES], job_words::folders(2));
        assert_eq!(values[job_editor::SCHEDULE], "Daily at 02:00");
        assert!(says(&text, job_words::DELETE), "deleting is under the sections");
        assert!(says(&text, job_words::CHIP_FOLDERS), "and the header says what the job is of");

        // The line follows the draft, before anything is saved.
        app.screens.job_editor.draft.as_mut().expect("open").sources.pop();
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, &job_words::folders(1)));
    }

    #[test]
    fn clicking_a_section_shows_it_and_ctrl_arrows_walk_them() {
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        assert_eq!(app.screens.job_editor.tab, job_editor::SOURCES);
        click(&mut app, &ctx, WIDE, job_words::RETENTION);
        assert_eq!(app.screens.job_editor.tab, job_editor::RETENTION);
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, job_words::RETENTION_LEAD));

        key(&mut app, &ctx, Key::ArrowDown, Modifiers::COMMAND);
        assert_eq!(app.screens.job_editor.tab, job_editor::RETRY);
        key(&mut app, &ctx, Key::ArrowDown, Modifiers::COMMAND);
        assert_eq!(app.screens.job_editor.tab, job_editor::RETRY, "the last one is the last");
        for expected in [job_editor::RETENTION, job_editor::EXCLUSIONS, job_editor::SCHEDULE] {
            key(&mut app, &ctx, Key::ArrowUp, Modifiers::COMMAND);
            assert_eq!(app.screens.job_editor.tab, expected);
        }
        assert_eq!(*app.nav.current(), Route::JobEditor(fixtures::JOB_DEV));
    }

    #[test]
    fn a_change_marks_its_section_and_the_bar_counts_it() {
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        let text = painted(&mut app, &ctx, WIDE);
        assert!(!says(&text, job_words::SAVE), "nothing to save, no bar and no button");

        rename(&mut app, "Dev code, renamed");
        assert_eq!(app.screens.job_editor.dirty_sections(), vec![job_editor::SOURCES]);
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, &job_words::unsaved_in(1)));
        assert!(says(&text, job_words::changed::NAME));
        assert!(says(&text, job_words::SAVE) && says(&text, job_words::DISCARD));
        // The key is named the way this platform names it: the editor writes
        // Cmd+S on a Mac, and a test that looked for Ctrl+S everywhere passed
        // on Windows and Linux and failed there.
        let save_key = if cfg!(target_os = "macos") { "Cmd+S" } else { job_words::SAVE_HINT };
        assert!(says(&text, save_key), "the bar names the key");

        // A second section; the count is of changes, and both are named.
        let draft = app.screens.job_editor.draft.as_mut().expect("open");
        draft.schedule = Schedule::Manual;
        draft.retry.enabled = !draft.retry.enabled;
        assert_eq!(
            app.screens.job_editor.dirty_sections(),
            vec![job_editor::SOURCES, job_editor::SCHEDULE, job_editor::RETRY]
        );
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, &job_words::unsaved_across(3, 3)));

        // Every field has a section to be marked in.
        let changes = app.screens.job_editor.changes();
        assert_eq!(changes.len(), 3);
        assert!(changes.iter().all(|c| c.section < job_editor::SECTIONS.len()));
    }

    /// A retention policy or a bandwidth limit of the job's own was not
    /// compared, so changing only that left nothing to save.
    #[test]
    fn a_change_to_retention_alone_is_a_change() {
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        let draft = app.screens.job_editor.draft.as_mut().expect("open");
        draft.retention =
            Some(superbackup_core::model::RetentionPolicy { keep_daily: 31, ..Default::default() });
        assert!(app.screens.job_editor.dirty());
        assert_eq!(app.screens.job_editor.dirty_sections(), vec![job_editor::RETENTION]);
        let values = app.screens.job_editor.values(&app.data);
        assert!(values[job_editor::RETENTION].contains("31 daily"), "{values:?}");
    }

    // -- S16: save, discard and leaving -------------------------------------------

    #[test]
    fn save_sends_the_job_and_discard_puts_it_back() {
        let (mut app, ctx, handler) = seeded_app();
        open_job(&mut app, &ctx);
        rename(&mut app, "Renamed");
        app.screens.job_editor.patterns_text.push_str("\n*.tmp");
        app.discard_open_job();
        let state = &app.screens.job_editor;
        assert_eq!(state.draft.as_ref().expect("open").name, "Dev code");
        assert!(!state.dirty());
        assert!(!state.patterns_text.contains("*.tmp"), "the text box went back too");
        assert_eq!(handler.calls("job.update"), 0);

        rename(&mut app, "Renamed");
        // Ctrl+S, with the focus anywhere.
        key(&mut app, &ctx, Key::S, Modifiers::COMMAND);
        assert!(!app.screens.job_editor.dirty(), "saved is not dirty");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline && handler.calls("job.update") == 0 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            frame(&mut app, &ctx, WIDE);
        }
        assert_eq!(handler.calls("job.update"), 1);
        assert_eq!(*app.nav.current(), Route::JobEditor(fixtures::JOB_DEV), "and stays put");

        // With nothing changed the key does nothing at all.
        key(&mut app, &ctx, Key::S, Modifiers::COMMAND);
        std::thread::sleep(std::time::Duration::from_millis(50));
        frame(&mut app, &ctx, WIDE);
        assert_eq!(handler.calls("job.update"), 1);
    }

    #[test]
    fn a_job_that_is_not_valid_is_not_saved() {
        let (mut app, ctx, handler) = seeded_app();
        open_job(&mut app, &ctx);
        rename(&mut app, "");
        assert!(!app.save_open_job());
        assert!(app.screens.job_editor.dirty(), "the changes are still there");
        std::thread::sleep(std::time::Duration::from_millis(50));
        frame(&mut app, &ctx, WIDE);
        assert_eq!(handler.calls("job.update"), 0);
    }

    #[test]
    fn leaving_a_job_with_unsaved_changes_asks_once_and_can_be_cancelled() {
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        // Clean, there is nothing to ask.
        app.go(Route::Jobs);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::Jobs);
        assert!(app.modal.is_none());

        open_job(&mut app, &ctx);
        rename(&mut app, "Renamed");
        app.go(Route::Activity);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::JobEditor(fixtures::JOB_DEV), "brought back");
        let Some(gui::modals::Modal::Unsaved(asked)) = &app.modal else {
            panic!("leaving with changes asks");
        };
        assert_eq!(*asked.then, Route::Activity);
        assert_eq!(asked.tabs, job_words::SOURCES);
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, &copy::job_unsaved_body(job_words::SOURCES)));

        // Cancelled, the changes are where they were and nothing asks again
        // until the next attempt to leave.
        app.modal = None;
        frame(&mut app, &ctx, WIDE);
        assert!(app.modal.is_none());
        assert_eq!(app.screens.job_editor.draft.as_ref().expect("open").name, "Renamed");

        // Discarding lets go and goes where it was going.
        app.go(Route::Activity);
        frame(&mut app, &ctx, WIDE);
        assert!(matches!(app.modal, Some(gui::modals::Modal::Unsaved(_))));
        app.modal = None;
        app.discard_open_job();
        app.go(Route::Activity);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::Activity);
        assert!(app.modal.is_none());
    }

    #[test]
    fn making_a_destination_is_an_errand_and_the_job_waits_for_it() {
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        rename(&mut app, "Renamed");
        app.go(Route::NewDestination);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::NewDestination, "not brought back");
        assert!(app.modal.is_none(), "and not asked");
        app.new_destination_continue();
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::DestinationDraft);
        // Giving the errand up ends at the job, changes intact.
        app.go(Route::NewDestination);
        frame(&mut app, &ctx, WIDE);
        app.new_destination_cancel();
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::JobEditor(fixtures::JOB_DEV));
        assert!(app.modal.is_none());
        assert_eq!(app.screens.job_editor.draft.as_ref().expect("open").name, "Renamed");
    }

    #[test]
    fn a_deleted_job_is_not_asked_about() {
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        rename(&mut app, "Renamed");
        app.data.jobs.retain(|job| job.id != fixtures::JOB_DEV);
        app.go(Route::Jobs);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::Jobs);
        assert!(app.modal.is_none());
        assert!(app.screens.job_editor.draft.is_none());
    }

    // -- S16 over a job that does not exist yet -----------------------------------

    #[test]
    fn a_new_job_is_created_from_the_editor_and_not_before() {
        let (mut app, ctx, handler) = seeded_app();
        app.begin_new_job();
        frame(&mut app, &ctx, WIDE);
        app.new_job_continue();
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, job_words::NEW_NEEDS), "it says what is missing");
        assert!(says(&text, job_words::CREATE) && says(&text, job_words::RUN_AFTER));
        assert!(!says(&text, job_words::DELETE), "there is nothing to delete yet");
        assert!(says(&text, job_words::START_FROM), "the old templates are a choice in Sources");
        assert!(!app.save_open_job(), "an empty job is not created");
        assert_eq!(handler.calls("job.create"), 0);

        // Filled in, Ctrl+S creates it and the list is where it shows up.
        let folder = std::env::temp_dir();
        let draft = app.screens.job_editor.draft.as_mut().expect("a draft");
        draft.name = "Pictures".into();
        draft.sources.push(superbackup_core::model::Source::new(folder));
        draft.destination_ids.push(fixtures::DEST_LOCAL);
        app.screens.job_editor.run_after = false;
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, job_words::NEW_READY));
        key(&mut app, &ctx, Key::S, Modifiers::COMMAND);
        assert_eq!(*app.nav.current(), Route::Jobs);
        assert!(app.screens.job_editor.draft.is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline && handler.calls("job.create") == 0 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            frame(&mut app, &ctx, WIDE);
        }
        assert_eq!(handler.calls("job.create"), 1);
        assert_eq!(handler.calls("job.run"), 0, "it was not asked to run");

        // Going back finds no half-made job to make a second time.
        app.go(Route::JobDraft);
        let text = painted(&mut app, &ctx, WIDE);
        assert!(says(&text, job_words::NOTHING_OPEN));
    }

    #[test]
    fn an_untouched_new_job_is_let_go_and_a_touched_one_is_asked_about() {
        let (mut app, ctx, _handler) = seeded_app();
        app.begin_new_job();
        frame(&mut app, &ctx, WIDE);
        app.new_job_continue();
        frame(&mut app, &ctx, WIDE);
        app.go(Route::Jobs);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::Jobs);
        assert!(app.modal.is_none() && app.screens.job_editor.draft.is_none());

        app.begin_new_job();
        frame(&mut app, &ctx, WIDE);
        app.new_job_continue();
        frame(&mut app, &ctx, WIDE);
        rename(&mut app, "Half made");
        app.go(Route::Jobs);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(*app.nav.current(), Route::JobDraft);
        assert!(matches!(app.modal, Some(gui::modals::Modal::Unsaved(_))));
    }

    // -- S16: nothing the old editor had is gone ----------------------------------

    #[test]
    fn every_field_of_the_old_editor_is_in_a_section() {
        use copy::job as old;
        let homes: [(usize, Vec<&str>); 6] = [
            (
                job_editor::SOURCES,
                vec![
                    old::NAME,
                    old::DESCRIPTION,
                    old::PROJECT,
                    old::TAGS,
                    old::TAGS_PLACEHOLDER,
                    old::SOURCES_TITLE,
                    old::SOURCES_HINT,
                    old::SOURCES_ADD,
                ],
            ),
            (
                job_editor::DESTINATIONS,
                vec![
                    old::DEST_NEW,
                    old::DEST_CONTINUE_ON_ERROR,
                    old::DEST_CONTINUE_BODY,
                    "Local repo",
                    "OneDrive",
                    "StorJ offsite",
                    "Desktop mirror",
                ],
            ),
            (
                job_editor::SCHEDULE,
                vec![
                    old::SCHEDULE_MANUAL,
                    old::SCHEDULE_INTERVAL,
                    old::SCHEDULE_WORKHOURS,
                    old::SCHEDULE_DAILY,
                    old::SCHEDULE_WEEKLY,
                    old::SCHEDULE_CRON,
                    old::SCHEDULE_ONCHANGE,
                    old::CONDITIONS_TITLE,
                    old::CONDITIONS_METERED,
                    old::CONDITIONS_BATTERY,
                ],
            ),
            (
                job_editor::EXCLUSIONS,
                vec![
                    old::EXCL_LEAD,
                    old::EXCL_SELECT_DEFAULTS,
                    old::EXCL_CLEAR_ALL,
                    old::EXCL_GITIGNORE,
                    old::EXCL_UNREADABLE,
                    old::EXCL_CACHEDIR,
                    old::EXCL_MAX_SIZE,
                    old::EXCL_CUSTOM,
                ],
            ),
            (
                job_editor::RETENTION,
                vec![old::RETENTION_PER_DEST, old::RETENTION_CUSTOM, old::RETENTION_MIRROR_NOTE],
            ),
            (
                job_editor::RETRY,
                vec![
                    old::RETRY_GROUP,
                    old::RETRY_ON,
                    old::RETRY_EVERY,
                    old::RETRY_ATTEMPTS,
                    old::TIMEOUT,
                    old::BANDWIDTH_TITLE,
                    old::BANDWIDTH_GLOBAL,
                    old::BANDWIDTH_CUSTOM,
                    old::HOOKS_TITLE,
                    old::HOOKS_BEFORE,
                    old::HOOKS_AFTER_SUCCESS,
                    old::HOOKS_AFTER_FAILURE,
                ],
            ),
        ];
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        // The parts that only show for a choice that is made: make them.
        let draft = app.screens.job_editor.draft.as_mut().expect("open");
        draft.retry.enabled = true;
        draft.retention = Some(Default::default());
        for (section, labels) in &homes {
            app.screens.job_editor.open_tab(*section);
            let text = painted(&mut app, &ctx, TALL);
            for label in labels {
                assert!(says(&text, label), "{} lost {label:?}", job_editor::SECTIONS[*section]);
            }
        }
        // And the validation is the one it always was.
        let draft = app.screens.job_editor.draft.clone().expect("open");
        let others: Vec<_> =
            app.data.jobs.iter().filter(|job| job.id != draft.id).cloned().collect();
        let check = |job| gui::validation::validate_job(job, &others, &app.data.destinations);
        assert!(check(&draft).ok(), "the fixture job is valid: {:?}", check(&draft).summary());
        let mut empty = draft.clone();
        empty.destination_ids.clear();
        assert!(!check(&empty).ok());
    }

    #[test]
    fn the_schedule_the_wizard_offered_is_still_offered() {
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        app.screens.job_editor.open_tab(job_editor::SCHEDULE);
        click(&mut app, &ctx, TALL, copy::job::SCHEDULE_WORKHOURS);
        let draft = app.screens.job_editor.draft.as_ref().expect("open");
        assert_eq!(
            draft.schedule,
            Schedule::Cron { expression: job_editor::WORK_HOURS_CRON.to_string() }
        );
        assert_eq!(app.screens.job_editor.dirty_sections(), vec![job_editor::SCHEDULE]);
    }

    // -- S17: the destination chooser -----------------------------------------------

    fn destination_of(app: &mut App, ctx: &egui::Context, kind: DestKind) {
        app.go(Route::NewDestination);
        frame(app, ctx, WIDE);
        app.screens.new_destination.selected = kind;
        app.new_destination_continue();
        frame(app, ctx, WIDE);
    }

    #[test]
    fn every_new_destination_control_opens_the_chooser() {
        let (mut app, ctx, _handler) = seeded_app();
        app.go(Route::Destinations);
        click(&mut app, &ctx, WIDE, copy::dest::NEW);
        assert_eq!(*app.nav.current(), Route::NewDestination);
        let text = painted(&mut app, &ctx, TALL);
        assert!(says(&text, dest_words::HEADING));
        for title in [
            dest_words::LOCAL,
            dest_words::ONEDRIVE,
            dest_words::GOOGLE,
            dest_words::S3,
            dest_words::COPY,
            dest_words::MIRROR,
        ] {
            assert!(says(&text, title), "the row {title:?}");
        }
        assert!(says(&text, dest_words::HAVE), "and what there already is");
        assert!(app.screens.destination_editor.draft.is_none(), "choosing makes nothing");

        let (mut app, ctx, _handler) = seeded_app();
        app.data.destinations.clear();
        app.go(Route::Destinations);
        click(&mut app, &ctx, WIDE, copy::empty::DESTINATIONS.primary.expect("an action"));
        assert_eq!(*app.nav.current(), Route::NewDestination);
        let text = painted(&mut app, &ctx, TALL);
        assert!(says(&text, dest_words::HAVE_NONE));
        assert!(!app.new_destination_offered(DestKind::Copy), "nothing to copy yet");

        // From a job: the same page.
        let (mut app, ctx, _handler) = seeded_app();
        open_job(&mut app, &ctx);
        app.screens.job_editor.open_tab(job_editor::DESTINATIONS);
        click(&mut app, &ctx, TALL, copy::job::DEST_NEW);
        assert_eq!(*app.nav.current(), Route::NewDestination);
    }

    #[test]
    fn each_kind_of_destination_opens_its_own_editor() {
        // A folder.
        let (mut app, ctx, _handler) = seeded_app();
        destination_of(&mut app, &ctx, DestKind::Local);
        assert_eq!(*app.nav.current(), Route::DestinationDraft);
        let draft = app.screens.destination_editor.draft.clone().expect("a draft");
        assert!(matches!(draft.kind, DestinationKind::LocalRepository { .. }));
        assert!(draft.encryption.is_some() && draft.replicate_from.is_none());
        assert!(app.screens.destination_editor.creating());

        // OneDrive.
        let (mut app, ctx, _handler) = seeded_app();
        destination_of(&mut app, &ctx, DestKind::OneDrive);
        let draft = app.screens.destination_editor.draft.clone().expect("a draft");
        assert!(matches!(draft.kind, DestinationKind::OneDrive { .. }));

        // A plain copy: the one kind that is not encrypted.
        let (mut app, ctx, _handler) = seeded_app();
        destination_of(&mut app, &ctx, DestKind::Mirror);
        let draft = app.screens.destination_editor.draft.clone().expect("a draft");
        assert!(matches!(draft.kind, DestinationKind::LocalMirror { .. }));
        assert!(draft.encryption.is_none());

        // S3 with a provider already saved: that provider, chosen.
        let (mut app, ctx, _handler) = seeded_app();
        destination_of(&mut app, &ctx, DestKind::S3);
        assert_eq!(*app.nav.current(), Route::DestinationDraft);
        let draft = app.screens.destination_editor.draft.clone().expect("a draft");
        let DestinationKind::S3 { provider_id, .. } = draft.kind else {
            panic!("an S3 destination: {:?}", draft.kind)
        };
        assert_eq!(provider_id, fixtures::PROVIDER_STORJ);

        // S3 with a preset nobody has a key for: the provider first, already
        // of that flavour, and the destination waits for it.
        let (mut app, ctx, _handler) = seeded_app();
        let wasabi = new_destination::S3_PRESETS
            .iter()
            .position(|(flavour, _)| *flavour == S3Flavour::Wasabi)
            .expect("a preset");
        app.screens.new_destination.s3_preset = Some(wasabi);
        destination_of(&mut app, &ctx, DestKind::S3);
        assert_eq!(*app.nav.current(), Route::NewProvider);
        assert!(app.screens.destination_editor.awaiting_new_provider);
        let provider = app.screens.provider_editor.draft.clone().expect("a provider draft");
        assert_eq!(provider.s3().expect("an S3 provider").flavour, S3Flavour::Wasabi);
        assert!(app.screens.destination_editor.creating(), "the destination is still open");
    }

    #[test]
    fn google_drive_goes_by_the_way_that_was_chosen() {
        // No account saved: signing in is the next thing.
        let (mut app, ctx, _handler) = seeded_app();
        destination_of(&mut app, &ctx, DestKind::Google);
        assert_eq!(*app.nav.current(), Route::GoogleSetup);
        assert!(app.screens.google_setup.opened.is_empty(), "and no browser yet");
        let draft = app.screens.destination_editor.draft.clone().expect("a draft");
        assert!(matches!(draft.kind, DestinationKind::GoogleDrive { .. }));

        // An account saved: the editor, which offers it.
        let (mut app, ctx, _handler) = seeded_app();
        fixtures::add_google(&mut app.data, false);
        destination_of(&mut app, &ctx, DestKind::Google);
        assert_eq!(*app.nav.current(), Route::DestinationDraft);
        let text = painted(&mut app, &ctx, TALL);
        assert!(says(&text, dest_words::NAME_GOOGLE), "the name suggested fits the kind");

        // The Drive app's folder: an ordinary repository inside it.
        let (mut app, ctx, _handler) = seeded_app();
        let root = std::env::temp_dir().join("sb-test-drive-that-is-not-read").join("My Drive");
        let mount = superbackup_core::platform::gdrive::GoogleDriveAccount {
            path: root.clone(),
            display_name: "Google Drive".into(),
            email: None,
            available_bytes: 0,
            total_bytes: 0,
            mode: superbackup_core::platform::gdrive::DriveMode::Mirrored,
            warnings: Vec::new(),
        };
        let expected = mount.suggested_repository_root();
        app.screens.destination_editor.gdrive = Some(vec![mount]);
        app.screens.new_destination.google_app_folder = true;
        destination_of(&mut app, &ctx, DestKind::Google);
        assert_eq!(*app.nav.current(), Route::DestinationDraft);
        let draft = app.screens.destination_editor.draft.clone().expect("a draft");
        let DestinationKind::LocalRepository { path } = draft.kind else {
            panic!("a local repository: {:?}", draft.kind)
        };
        assert_eq!(path, expected);
    }

    #[test]
    fn a_copy_of_another_destination_is_chosen_in_two_steps() {
        let (mut app, ctx, _handler) = seeded_app();
        app.go(Route::NewDestination);
        frame(&mut app, &ctx, WIDE);
        app.screens.new_destination.selected = DestKind::Copy;
        app.screens.new_destination.copy_source = Some(fixtures::DEST_ONEDRIVE);
        app.new_destination_continue();
        assert_eq!(*app.nav.current(), Route::NewDestination, "the same page, for where it goes");
        assert_eq!(app.screens.new_destination.copy_of, Some(fixtures::DEST_ONEDRIVE));
        let text = painted(&mut app, &ctx, TALL);
        assert!(says(&text, &dest_words::copy_banner("OneDrive")));
        assert!(!app.new_destination_offered(DestKind::Mirror), "a mirror holds no repository");
        assert!(!app.new_destination_offered(DestKind::Copy));

        app.screens.new_destination.selected = DestKind::Local;
        app.new_destination_continue();
        assert_eq!(*app.nav.current(), Route::DestinationDraft);
        let draft = app.screens.destination_editor.draft.clone().expect("a draft");
        assert_eq!(draft.replicate_from, Some(fixtures::DEST_ONEDRIVE));
        assert_eq!(app.screens.new_destination.copy_of, None, "and only that one");
    }

    #[test]
    fn the_name_suggested_fits_the_kind() {
        use gui::screens::destination_editor::name_placeholder;
        let (app, _ctx, _handler) = seeded_app();
        let mut seen = std::collections::BTreeSet::new();
        for index in 0..gui::screens::destinations::KIND_CHOICES.len() {
            let kind = gui::screens::destinations::kind_for_index(
                index,
                Default::default(),
                Some(fixtures::PROVIDER_STORJ),
            );
            seen.insert(name_placeholder(&kind));
        }
        assert_eq!(seen.len(), 5, "one suggestion per kind: {seen:?}");
        let google = DestinationKind::GoogleDrive {
            provider_id: uuid::Uuid::nil(),
            folder_id: String::new(),
            folder_path: String::new(),
        };
        assert_eq!(name_placeholder(&google), dest_words::NAME_GOOGLE);
        assert_ne!(name_placeholder(&google), dest_words::NAME_LOCAL);
        drop(app);
    }

    /// The editor used to keep the first unsaved destination of a session and
    /// open every later "New destination" on it.
    #[test]
    fn a_second_new_destination_starts_empty() {
        let (mut app, ctx, _handler) = seeded_app();
        destination_of(&mut app, &ctx, DestKind::Local);
        let first = app.screens.destination_editor.draft.as_mut().expect("a draft");
        first.name = "Left over".into();
        let first_id = first.id;
        app.screens.destination_editor.path_input = "somewhere".into();
        destination_of(&mut app, &ctx, DestKind::OneDrive);
        let second = app.screens.destination_editor.draft.clone().expect("a draft");
        assert!(second.name.is_empty() && second.id != first_id);
        assert!(app.screens.destination_editor.path_input.is_empty());

        // And the kind is changed on the page it was chosen on.
        let text = painted(&mut app, &ctx, TALL);
        assert!(says(&text, dest_words::CHANGE_KIND));
        click(&mut app, &ctx, TALL, dest_words::CHANGE_KIND);
        assert_eq!(*app.nav.current(), Route::NewDestination);
    }

    #[test]
    fn the_destination_chooser_answers_to_the_keyboard() {
        let (mut app, ctx, _handler) = seeded_app();
        app.go(Route::NewDestination);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.screens.new_destination.selected, DestKind::Local);
        key(&mut app, &ctx, Key::Num4, Modifiers::ALT);
        assert_eq!(app.screens.new_destination.selected, DestKind::S3);
        key(&mut app, &ctx, Key::Num2, Modifiers::ALT);
        assert_eq!(app.screens.new_destination.selected, DestKind::OneDrive);
        key(&mut app, &ctx, Key::Enter, Modifiers::NONE);
        assert_eq!(*app.nav.current(), Route::DestinationDraft);
        let draft = app.screens.destination_editor.draft.clone().expect("a draft");
        assert!(matches!(draft.kind, DestinationKind::OneDrive { .. }));

        app.go(Route::NewDestination);
        frame(&mut app, &ctx, WIDE);
        key(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert_eq!(*app.nav.current(), Route::Destinations);

        app.go(Route::NewDestination);
        frame(&mut app, &ctx, WIDE);
        key(&mut app, &ctx, Key::Num1, Modifiers::ALT);
        key(&mut app, &ctx, Key::Enter, Modifiers::COMMAND);
        assert_eq!(*app.nav.current(), Route::DestinationDraft);
    }

    // -- and all of it fits, in every theme, and comes to rest ----------------------

    /// One page of this module: its name, and how to get to it.
    type Page = (&'static str, Box<dyn Fn(&mut App)>);

    fn pages(app: &mut App) -> Vec<Page> {
        app.show_machine(fixtures::engines());
        vec![
            ("new job", Box::new(|app: &mut App| app.begin_new_job())),
            ("job", Box::new(|app: &mut App| app.go(Route::JobEditor(fixtures::JOB_DEV)))),
            (
                "job draft",
                Box::new(|app: &mut App| {
                    app.begin_new_job();
                    app.new_job_continue();
                }),
            ),
            ("new destination", Box::new(|app: &mut App| app.go(Route::NewDestination))),
            (
                "destination draft",
                Box::new(|app: &mut App| {
                    app.go(Route::NewDestination);
                    app.screens.new_destination.selected = DestKind::S3;
                    app.new_destination_continue();
                }),
            ),
        ]
    }

    #[test]
    fn the_choosers_and_the_editor_fit_every_supported_width() {
        for size in [egui::vec2(900.0, 600.0), egui::vec2(1100.0, 720.0), egui::vec2(1600.0, 900.0)]
        {
            let (mut app, ctx, _handler) = seeded_app();
            for (name, open) in pages(&mut app) {
                open(&mut app);
                for section in 0..job_editor::SECTIONS.len() {
                    app.screens.job_editor.open_tab(section);
                    frame(&mut app, &ctx, size);
                    let widest = widest_x(&mut app, &ctx, size);
                    assert!(
                        widest <= size.x + 0.5,
                        "{name} (section {section}) at {}px draws out to {widest}",
                        size.x
                    );
                    if !name.starts_with("job") {
                        break;
                    }
                }
                // Leave nothing half made for the next page to be asked about.
                app.screens.job_editor.close();
                app.modal = None;
            }
        }
    }

    #[test]
    fn the_choosers_and_the_editor_render_in_every_built_in_theme() {
        let scratch =
            std::env::temp_dir().join(format!("sb-gui-choosers-{}", uuid::Uuid::new_v4().simple()));
        let (mut app, ctx, _handler) = seeded_app();
        app.look = gui::appearance::Look::open_at(scratch.clone());
        let built_in = gui::themes::built_in();
        assert_eq!(built_in.themes.len(), 10);
        for theme in &built_in.themes {
            let mode = if theme.dark {
                superbackup_core::model::Theme::Dark
            } else {
                superbackup_core::model::Theme::Light
            };
            app.look.set_mode(mode).expect("a mode can be chosen");
            app.look.set_theme(&theme.id).expect("a built-in theme can be chosen");
            for (_, open) in pages(&mut app) {
                open(&mut app);
                frame(&mut app, &ctx, WIDE);
                frame(&mut app, &ctx, egui::vec2(900.0, 600.0));
                app.screens.job_editor.close();
                app.modal = None;
            }
        }
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn the_choosers_and_the_editor_come_to_rest() {
        let (mut app, ctx, _handler) = seeded_app();
        if let Some(s) = &mut app.data.snapshot {
            s.active_runs.clear();
        }
        app.toasts.clear();
        for (name, open) in pages(&mut app) {
            open(&mut app);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut quiet = 0;
            while quiet < 5 && std::time::Instant::now() < deadline {
                let output = frame_with(&mut app, &ctx, WIDE, Modifiers::NONE, Vec::new());
                let idle = output
                    .viewport_output
                    .values()
                    .all(|v| v.repaint_delay >= std::time::Duration::from_secs(1));
                if idle {
                    quiet += 1;
                } else {
                    quiet = 0;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            assert!(quiet >= 5, "{name} keeps asking for repaints");
            app.screens.job_editor.close();
            app.modal = None;
        }
    }

    /// The found lines come from looking at the PC: its folders, its disks,
    /// the OneDrive and Google Drive apps. Only the window that talks to a
    /// real daemon does that. One built any other way — every test here, the
    /// gallery — is told what there is, and where nobody told it, it has
    /// found nothing rather than gone and looked.
    #[test]
    fn a_window_without_a_real_daemon_looks_at_nothing_on_this_pc() {
        let (mut app, ctx, _) = seeded_app();
        // As if nobody had told it anything, which is what a window built
        // without `preview_mode` would be.
        app.screens.new_job.machine = None;
        app.screens.new_destination = Default::default();
        app.screens.destination_editor.gdrive = None;

        app.go(Route::NewJob);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.screens.new_job.machine, Some(new_job::Machine::default()));

        app.go(Route::NewDestination);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.screens.new_destination.machine, Some(new_destination::Machine::default()));
        assert!(
            app.screens.destination_editor.gdrive.is_none(),
            "the chooser looked for the Google Drive app"
        );
    }
}

/// The Containers and WSL sections against a daemon: what they ask it, what
/// they do with what it says, and what they send it when a person acts.
///
/// The daemon is the mock, behind [`Scripted`], which writes down every
/// request and can answer one itself — a doubled engine, a refusal, a
/// service account — where the mock's fixed machine is not the case in
/// hand. No engine, no `wsl.exe` and no process of any kind is involved.
mod containers_and_wsl {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use super::*;
    use egui::{Event, Key, Modifiers};
    use gui::copy_sections as words;
    use gui::daemon::{wait_for, Daemon, LIFECYCLE_WAIT, LOG_WAIT};
    use gui::engines::{Engines, LOG_TAIL};
    use gui::nav::{ContainersPage, Route, SettingsSection, WslPage};
    use gui::sections::Visibility;
    use superbackup_core::containers::docker::endpoint::EngineProduct;
    use superbackup_core::containers::view::{EngineStatus, WslAvailability};
    use superbackup_core::ipc::protocol::{
        ContainerEnginesReply, ContainerVerb, ContainersReply, Reply, Request, StreamItem,
        TerminalReply, Topic,
    };
    use superbackup_core::ipc::testing::{MOCK_CONTAINER, MOCK_ENGINE, MOCK_STOPPED_CONTAINER};
    use superbackup_core::Error;

    const WIDE: egui::Vec2 = egui::vec2(1280.0, 800.0);

    type Answer = Box<dyn Fn(&Request) -> Option<superbackup_core::Result<Reply>> + Send + Sync>;
    type Pending<T> = Pin<Box<dyn Future<Output = T> + Send>>;

    /// The mock daemon, with a record of what it was asked and the chance to
    /// answer in its place.
    struct Scripted {
        handler: Arc<MockHandler>,
        inner: Arc<MockDaemon>,
        asked: Mutex<Vec<Request>>,
        answer: Mutex<Option<Answer>>,
        /// While set, a start, stop or restart is not answered.
        hold: AtomicBool,
    }

    impl Scripted {
        fn new() -> Arc<Scripted> {
            let handler = Arc::new(MockHandler::new());
            Arc::new(Scripted {
                inner: Arc::new(MockDaemon::new(handler.clone())),
                handler,
                asked: Mutex::new(Vec::new()),
                answer: Mutex::new(None),
                hold: AtomicBool::new(false),
            })
        }

        fn answering(
            self: &Arc<Self>,
            answer: impl Fn(&Request) -> Option<superbackup_core::Result<Reply>> + Send + Sync + 'static,
        ) {
            *self.answer.lock().expect("the script") = Some(Box::new(answer));
        }

        /// Every request with this command name, in the order it was sent.
        fn sent(&self, command: &str) -> Vec<Request> {
            let asked = self.asked.lock().expect("the record");
            asked.iter().filter(|r| r.command() == command).cloned().collect()
        }

        fn count(&self, command: &str) -> usize {
            self.sent(command).len()
        }

        fn total(&self) -> usize {
            self.asked.lock().expect("the record").len()
        }
    }

    impl Daemon for Scripted {
        fn call(self: Arc<Self>, request: Request) -> Pending<superbackup_core::Result<Reply>> {
            self.asked.lock().expect("the record").push(request.clone());
            Box::pin(async move {
                let lifecycle = matches!(
                    request,
                    Request::ContainersStart { .. }
                        | Request::ContainersStop { .. }
                        | Request::ContainersRestart { .. }
                );
                while lifecycle && self.hold.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let scripted =
                    self.answer.lock().expect("the script").as_ref().and_then(|a| a(&request));
                match scripted {
                    Some(reply) => reply,
                    None => self.inner.clone().call(request).await,
                }
            })
        }

        fn stream(
            self: Arc<Self>,
            topics: Vec<Topic>,
            sink: tokio::sync::mpsc::UnboundedSender<StreamItem>,
        ) -> Pending<superbackup_core::Result<()>> {
            self.inner.clone().stream(topics, sink)
        }
    }

    /// A window whose jobs and destinations are the fixture's and whose
    /// engines are whatever the daemon says: the store is live, and asks.
    fn window(daemon: Arc<Scripted>) -> (App, egui::Context) {
        let ctx = egui::Context::default();
        let mut app = App::new_with_daemon(&ctx, daemon);
        fixtures::seed(&mut app.data);
        app.preview_mode();
        app.engines = Engines::new();
        // WSL exists on this window's computer whatever the test runs on.
        app.engines.set_wsl_platform(true);
        (app, ctx)
    }

    /// Draw frames until `done`, or fail saying what never happened.
    fn until(app: &mut App, ctx: &egui::Context, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            frame(app, ctx, WIDE);
            if done(app) {
                return;
            }
            assert!(Instant::now() < deadline, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Frames for `time`, for something that must *not* happen to have had
    /// every chance to.
    fn pass(app: &mut App, ctx: &egui::Context, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            frame(app, ctx, WIDE);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn frame_with(
        app: &mut App,
        ctx: &egui::Context,
        modifiers: Modifiers,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, WIDE)),
            modifiers,
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.frame(ctx))
    }

    /// One key, then a frame for what it did to be drawn.
    fn key(app: &mut App, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
        frame_with(app, ctx, modifiers, vec![press(key, modifiers)]);
        frame(app, ctx, WIDE);
    }

    fn collect(shape: &egui::Shape, into: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => into.push(text.galley.text().to_string()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, into)),
            _ => {}
        }
    }

    fn painted(app: &mut App, ctx: &egui::Context) -> Vec<String> {
        frame(app, ctx, WIDE);
        frame(app, ctx, WIDE);
        let output = frame_with(app, ctx, Modifiers::NONE, Vec::new());
        let mut text = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut text);
        }
        text
    }

    fn says(text: &[String], needle: &str) -> bool {
        text.iter().any(|t| t.contains(needle))
    }

    /// The Containers list, open and filled from the mock's engine.
    fn containers_open() -> (App, egui::Context, Arc<Scripted>) {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        app.go(Route::Containers(ContainersPage::Containers));
        until(&mut app, &ctx, "the containers were listed", |app| {
            app.engines.loaded.iter().all(|l| *l)
        });
        (app, ctx, script)
    }

    // -- data arriving, and changing -------------------------------------------

    #[test]
    fn the_lists_are_what_the_daemon_listed() {
        let (mut app, ctx, script) = containers_open();
        let text = painted(&mut app, &ctx);
        for expected in ["shop-db-1", "scratch", "postgres:16", "Running · 2 h", "Exited (0) · 6 h"]
        {
            assert!(says(&text, expected), "{expected} is not on screen: {text:?}");
        }
        // The group the mock's project makes, and the one for what is in none.
        assert!(says(&text, "shop"), "{text:?}");
        assert!(says(&text, words::docker::NOT_IN_PROJECT), "{text:?}");

        // The sidebar, the engine card and the status bar are drawn from the
        // same answer.
        let docker = app.found.docker.clone().expect("an engine was found");
        assert!(docker.counted);
        assert_eq!((docker.containers, docker.running), (2, 1));
        assert_eq!(docker.endpoint, MOCK_ENGINE);
        assert!(says(&text, "1 of 2 containers running"), "the engine card: {text:?}");

        // Every listing named the engine it was about.
        for command in
            ["containers.list", "containers.volumes", "containers.images", "containers.networks"]
        {
            let sent = script.sent(command);
            assert!(!sent.is_empty(), "{command} was never asked");
            for request in sent {
                let json = serde_json::to_string(&request).expect("a request is JSON");
                assert!(json.contains(MOCK_ENGINE), "{command} did not name its engine: {json}");
            }
        }

        for (page, expected) in [
            (ContainersPage::Compose, "shop"),
            (ContainersPage::Images, "postgres"),
            (ContainersPage::Volumes, "shop_db"),
            (ContainersPage::Networks, "bridge"),
        ] {
            app.go(Route::Containers(page));
            let text = painted(&mut app, &ctx);
            assert!(says(&text, expected), "{page:?} does not show {expected}: {text:?}");
        }

        app.go(Route::Wsl(WslPage::Distributions));
        until(&mut app, &ctx, "the distributions were listed", |app| app.engines.wsl.is_some());
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "Ubuntu"), "{text:?}");
        assert!(says(&text, words::wsl::MANAGED_TITLE), "docker-desktop has its own block");
    }

    #[test]
    fn an_announced_change_is_listed_again_and_drawn() {
        let (mut app, ctx, script) = containers_open();
        until(&mut app, &ctx, "the window subscribed", |app| app.bridge.watching_engines());

        let mut rows = app.engines.containers.clone();
        let mut new = rows[1].clone();
        new.id = "3".repeat(64);
        new.name = "arrived-later".to_string();
        rows.push(new);
        script.answering(move |request| match request {
            Request::ContainersList { .. } => Some(Ok(Reply::Containers(ContainersReply {
                engine: MOCK_ENGINE.to_string(),
                containers: rows.clone(),
                projects: Vec::new(),
                truncated: false,
            }))),
            _ => None,
        });
        let before = script.count("containers.list");
        // The subscription is the worker's, and opens a moment after the
        // window asks for it.
        let deadline = Instant::now() + Duration::from_secs(10);
        while script.handler.publish(StreamItem::containers_changed(MOCK_ENGINE)) < 2 {
            assert!(Instant::now() < deadline, "nobody was listening for containers.changed");
            std::thread::sleep(Duration::from_millis(10));
            frame(&mut app, &ctx, WIDE);
        }
        until(&mut app, &ctx, "the new container was listed", |app| {
            app.engines.containers.len() == 3
        });
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "arrived-later"), "{text:?}");
        assert!(script.count("containers.list") > before);
        assert_eq!(app.found.docker.as_ref().map(|d| d.containers), Some(3), "the sidebar's count");
    }

    // -- one engine at two addresses ---------------------------------------------

    fn doubled() -> ContainerEnginesReply {
        let kiri = "npipe:////./pipe/kiri";
        let default = "npipe:////./pipe/docker_engine";
        let first =
            fixtures::engine_summary("kiri", kiri, EngineProduct::Kiri, EngineStatus::Ok, true);
        let mut second = fixtures::engine_summary(
            "default",
            default,
            EngineProduct::Kiri,
            EngineStatus::Ok,
            false,
        );
        second.same_as = Some(kiri.to_string());
        ContainerEnginesReply {
            engines: vec![first, second],
            notes: Vec::new(),
            docker_cli: true,
            service_account: false,
        }
    }

    #[test]
    fn an_engine_that_answers_at_two_addresses_is_one_engine_and_one_listing() {
        let script = Scripted::new();
        script.answering(|request| match request {
            Request::ContainersEngines {} => Some(Ok(Reply::ContainerEngines(doubled()))),
            _ => None,
        });
        let (mut app, ctx) = window(script.clone());
        app.go(Route::Containers(ContainersPage::Containers));
        until(&mut app, &ctx, "the containers were listed", |app| {
            app.engines.loaded.iter().all(|l| *l)
        });
        assert_eq!(app.engines.engines.len(), 1, "{:?}", app.engines.engines);
        let docker = app.found.docker.clone().expect("the engine");
        assert_eq!(docker.context, "kiri");
        assert_eq!(docker.contexts.len(), 1, "one line in Settings, not two");

        // Settings lists it once.
        app.go(Route::Settings(SettingsSection::Containers));
        let text = painted(&mut app, &ctx);
        let lines = text.iter().filter(|t| t.starts_with("Running · 2 containers")).count();
        assert_eq!(lines, 1, "{text:?}");
        assert!(!text.iter().any(|t| t == "default"), "the double is not a second engine");

        // The daemon announces a change once for each address. That is one
        // change, and one listing.
        app.go(Route::Containers(ContainersPage::Containers));
        until(&mut app, &ctx, "the window subscribed", |app| app.bridge.watching_engines());
        pass(&mut app, &ctx, Duration::from_millis(300));
        let before = script.count("containers.list");
        let deadline = Instant::now() + Duration::from_secs(10);
        while script.handler.publish(StreamItem::containers_changed("npipe:////./pipe/kiri")) < 2 {
            assert!(Instant::now() < deadline, "nobody was listening for containers.changed");
            std::thread::sleep(Duration::from_millis(10));
        }
        script.handler.publish(StreamItem::containers_changed("npipe:////./pipe/docker_engine"));
        until(&mut app, &ctx, "the change was listed", |_| {
            script.count("containers.list") > before
        });
        pass(&mut app, &ctx, Duration::from_millis(500));
        assert_eq!(
            script.count("containers.list"),
            before + 1,
            "two announcements for one engine are one listing"
        );
    }

    // -- the states with no list (§13) --------------------------------------------

    fn shows(app: &mut App, ctx: &egui::Context, route: Route) -> Vec<String> {
        app.sections.prefs.show_containers = Visibility::Always;
        app.sections.prefs.show_wsl = Visibility::Always;
        app.go(route);
        painted(app, ctx)
    }

    #[test]
    fn every_state_without_a_list_says_what_is_the_matter() {
        let containers = Route::Containers(ContainersPage::Containers);
        let wsl = Route::Wsl(WslPage::Distributions);
        let (mut app, ctx, _handler) = seeded_app();

        // No engine on this PC.
        app.show_machine(Engines::frozen());
        let text = shows(&mut app, &ctx, containers.clone());
        assert!(says(&text, words::state::NO_ENGINE_TITLE), "{text:?}");

        // None that the daemon can see, because it is a service account.
        let mut machine = Engines::frozen();
        machine.service_account = true;
        app.show_machine(machine);
        let text = shows(&mut app, &ctx, containers.clone());
        assert!(says(&text, words::docker::SERVICE_TITLE), "{text:?}");
        assert!(!says(&text, words::state::NO_ENGINE_TITLE), "it is not known that there is none");

        // Installed, and off. Nothing here can start it, and nothing says so.
        app.show_machine(fixtures::engines_off());
        let text = shows(&mut app, &ctx, containers.clone());
        assert!(says(&text, &words::state::off_title("Docker Desktop")), "{text:?}");
        assert!(says(&text, words::state::TRY_AGAIN), "{text:?}");
        assert!(says(&text, words::docker::OFF_NO_START), "{text:?}");
        assert!(
            !text.iter().any(|t| t == "Start Docker Desktop" || t == "Start"),
            "the daemon starts no engine, so no button offers to: {text:?}"
        );

        // Running, and refusing this account.
        let mut machine = fixtures::engines_off();
        for engine in &mut machine.engines {
            engine.summary.status = EngineStatus::PermissionDenied;
        }
        app.show_machine(machine);
        let text = shows(&mut app, &ctx, containers.clone());
        let title = if cfg!(windows) {
            words::state::DENIED_TITLE_WINDOWS
        } else {
            words::state::DENIED_TITLE
        };
        assert!(says(&text, title), "{text:?}");

        // Found, and not something the daemon can talk to.
        let mut machine = fixtures::engines_off();
        for engine in &mut machine.engines {
            engine.summary.status = EngineStatus::Unsupported;
            engine.summary.reason = Some("It speaks API 1.12, and 1.41 is the oldest.".into());
        }
        app.show_machine(machine);
        let text = shows(&mut app, &ctx, containers.clone());
        assert!(says(&text, &words::docker::unusable_title("desktop-linux")), "{text:?}");
        assert!(says(&text, "API 1.12"), "the daemon's own reason is shown: {text:?}");

        // WSL: not installed, a service account, and a computer without it.
        for (availability, title) in [
            (WslAvailability::NotInstalled, words::state::NO_WSL_TITLE),
            (WslAvailability::ServiceAccount, words::wsl::SERVICE_TITLE),
            (WslAvailability::Failed, words::wsl::FAILED_TITLE),
        ] {
            let mut machine = fixtures::engines();
            if let Some(reply) = &mut machine.wsl {
                reply.availability = availability;
                reply.distros.clear();
            }
            app.show_machine(machine);
            let text = shows(&mut app, &ctx, wsl.clone());
            assert!(says(&text, title), "{availability:?}: {text:?}");
        }
        let mut machine = fixtures::engines();
        machine.set_wsl_platform(false);
        app.show_machine(machine);
        let text = shows(&mut app, &ctx, wsl.clone());
        assert!(says(&text, words::wsl::NOT_WINDOWS_TITLE), "{text:?}");

        // The two Snapshots pages, with no job that could have made one,
        // say so, and offer the way back.
        app.show_machine(fixtures::engines());
        let text = shows(&mut app, &ctx, Route::Containers(ContainersPage::Snapshots));
        assert!(says(&text, words::backup::SNAPSHOTS_NO_JOB_CONTAINERS), "{text:?}");
        assert!(says(&text, words::docker::SNAPSHOTS_BACK), "{text:?}");
        let text = shows(&mut app, &ctx, Route::Wsl(WslPage::Snapshots));
        assert!(says(&text, words::backup::SNAPSHOTS_NO_JOB_WSL), "{text:?}");
    }

    #[test]
    fn a_daemon_that_is_a_service_account_is_not_taken_for_a_pc_without_docker() {
        let script = Scripted::new();
        script.answering(|request| match request {
            Request::ContainersEngines {} => {
                Some(Ok(Reply::ContainerEngines(ContainerEnginesReply {
                    engines: Vec::new(),
                    notes: Vec::new(),
                    docker_cli: false,
                    service_account: true,
                })))
            }
            _ => None,
        });
        let (mut app, ctx) = window(script.clone());
        app.sections.prefs.show_containers = Visibility::Always;
        app.go(Route::Containers(ContainersPage::Containers));
        until(&mut app, &ctx, "the engines question was answered", |app| app.engines.asked);
        let text = painted(&mut app, &ctx);
        assert!(says(&text, words::docker::SERVICE_TITLE), "{text:?}");
        assert_eq!(script.count("containers.list"), 0, "there is no engine to list");
    }

    #[test]
    fn a_listing_that_fails_is_said_on_the_screen_that_wanted_it() {
        let script = Scripted::new();
        script.answering(|request| match request {
            Request::ContainersList { .. } => {
                Some(Err(Error::Ipc("the engine closed the connection".into())))
            }
            _ => None,
        });
        let (mut app, ctx) = window(script.clone());
        app.go(Route::Containers(ContainersPage::Containers));
        until(&mut app, &ctx, "the listing failed", |app| app.engines.list_error.is_some());
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "the engine closed the connection"), "{text:?}");
        assert!(says(&text, words::state::TRY_AGAIN), "{text:?}");
    }

    // -- start, stop, restart -----------------------------------------------------

    #[test]
    fn stopping_a_container_names_it_by_id_waits_long_enough_and_shows_that_it_is_waiting() {
        let (mut app, ctx, script) = containers_open();
        script.hold.store(true, Ordering::SeqCst);
        app.container_act(MOCK_CONTAINER, ContainerVerb::Stop);
        until(&mut app, &ctx, "the stop was sent", |_| script.count("containers.stop") == 1);

        let sent = script.sent("containers.stop").remove(0);
        match &sent {
            Request::ContainersStop { engine, id, timeout_secs } => {
                assert_eq!(id, MOCK_CONTAINER, "by id, never by name");
                assert_eq!(engine.as_deref(), Some(MOCK_ENGINE));
                assert_eq!(*timeout_secs, None, "the container's own timeout, not the window's");
            }
            other => panic!("{other:?}"),
        }
        // The daemon may take 100 s over a stop; the window waits longer
        // than that, and no longer than usual for anything else.
        let usual = Duration::from_secs(30);
        assert_eq!(wait_for(&sent, usual), LIFECYCLE_WAIT);
        assert!(LIFECYCLE_WAIT >= Duration::from_secs(110));
        for request in [
            Request::ContainersStart { engine: None, id: "x".into() },
            Request::ContainersRestart { engine: None, id: "x".into(), timeout_secs: None },
        ] {
            assert_eq!(wait_for(&request, usual), LIFECYCLE_WAIT);
        }
        let logs = Request::ContainersLogs {
            engine: None,
            id: "x".into(),
            tail: Some(LOG_TAIL),
            timestamps: None,
        };
        assert_eq!(wait_for(&logs, usual), LOG_WAIT);
        assert_eq!(wait_for(&Request::ContainersList { engine: None }, usual), usual);

        // In progress: the row says so, the window keeps drawing, and a
        // second press sends nothing.
        assert_eq!(app.engines.busy.get(MOCK_CONTAINER), Some(&ContainerVerb::Stop));
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "Stopping…"), "{text:?}");
        assert!(app.repaint_delay().is_some_and(|d| d <= Duration::from_millis(100)));
        app.container_act(MOCK_CONTAINER, ContainerVerb::Stop);
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.stop"), 1);

        // Done: it says what happened, and the list is asked for again.
        let lists = script.count("containers.list");
        script.hold.store(false, Ordering::SeqCst);
        until(&mut app, &ctx, "the stop was answered", |app| app.engines.busy.is_empty());
        let text = painted(&mut app, &ctx);
        assert!(says(&text, &words::docker::stopped("shop-db-1")), "{text:?}");
        until(&mut app, &ctx, "the list was read again", |_| {
            script.count("containers.list") > lists
        });
    }

    #[test]
    fn a_start_that_fails_says_why_and_marks_the_row() {
        let (mut app, ctx, script) = containers_open();
        script.answering(|request| match request {
            // What a request that outlived its wait comes back as.
            Request::ContainersStart { .. } => {
                Some(Err(Error::Ipc("the daemon did not answer in 110 s".into())))
            }
            _ => None,
        });
        app.container_act(MOCK_STOPPED_CONTAINER, ContainerVerb::Start);
        until(&mut app, &ctx, "the start failed", |app| {
            app.engines.failed.contains_key(MOCK_STOPPED_CONTAINER)
        });
        assert!(app.engines.busy.is_empty(), "the spinner stopped");
        let text = painted(&mut app, &ctx);
        assert!(
            says(&text, &words::docker::could_not(words::docker::VERB_START, "scratch")),
            "{text:?}"
        );
        assert!(says(&text, "did not answer in 110 s"), "the reason is the daemon's: {text:?}");
        match script.sent("containers.start").remove(0) {
            Request::ContainersStart { id, .. } => assert_eq!(id, MOCK_STOPPED_CONTAINER),
            other => panic!("{other:?}"),
        }

        // The next listing that still has the container keeps the mark; one
        // that does not, drops it.
        script.answering(|request| match request {
            Request::ContainersList { .. } => Some(Ok(Reply::Containers(ContainersReply {
                engine: MOCK_ENGINE.to_string(),
                containers: Vec::new(),
                projects: Vec::new(),
                truncated: false,
            }))),
            _ => None,
        });
        app.engines.refresh_all();
        until(&mut app, &ctx, "the list emptied", |app| app.engines.containers.is_empty());
        assert!(app.engines.failed.is_empty());
    }

    #[test]
    fn several_are_stopped_only_after_the_sheet_that_names_them() {
        let (mut app, ctx, script) = containers_open();
        // Two running containers, so that there are several to stop.
        let mut rows = app.engines.containers.clone();
        rows[1].state = "running".into();
        rows[1].status = "Up 5 minutes".into();
        script.answering(move |request| match request {
            Request::ContainersList { .. } => Some(Ok(Reply::Containers(ContainersReply {
                engine: MOCK_ENGINE.to_string(),
                containers: rows.clone(),
                projects: Vec::new(),
                truncated: false,
            }))),
            _ => None,
        });
        // Only the engine's lists: everything else on screen is the fixture's.
        app.engines.refresh_all();
        until(&mut app, &ctx, "both are running", |app| app.engines.running() == 2);

        key(&mut app, &ctx, Key::A, Modifiers::COMMAND);
        assert_eq!(app.screens.containers.containers.ticked.len(), 2, "Ctrl+A selects every row");
        let text = painted(&mut app, &ctx);
        assert!(says(&text, &words::list::selected(2)), "{text:?}");

        app.act_on_many(
            ContainerVerb::Stop,
            app.screens.containers.containers.ticked.iter().cloned().collect(),
        );
        let text = painted(&mut app, &ctx);
        assert!(says(&text, &words::docker::stop_title(2)), "{text:?}");
        assert!(says(&text, "shop-db-1") && says(&text, "scratch"), "{text:?}");
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.stop"), 0, "nothing is stopped by opening the sheet");

        // Escape is "no".
        key(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert!(app.screens.containers.confirm.is_none());
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.stop"), 0);

        app.act_on_many(
            ContainerVerb::Stop,
            app.screens.containers.containers.ticked.iter().cloned().collect(),
        );
        app.answer_confirm(true);
        until(&mut app, &ctx, "both stops were sent", |_| script.count("containers.stop") == 2);
        let mut ids: Vec<String> = script
            .sent("containers.stop")
            .into_iter()
            .map(|r| match r {
                Request::ContainersStop { id, .. } => id,
                other => panic!("{other:?}"),
            })
            .collect();
        ids.sort();
        assert_eq!(ids, [MOCK_CONTAINER.to_string(), MOCK_STOPPED_CONTAINER.to_string()]);
    }

    // -- logs ---------------------------------------------------------------------

    #[test]
    fn the_log_is_a_bounded_tail_read_once_and_again_only_when_asked() {
        let (mut app, ctx, script) = containers_open();
        app.open_container(MOCK_CONTAINER, gui::screens::containers::TAB_LOGS);
        until(&mut app, &ctx, "the log was read", |app| {
            app.engines.logs.get(MOCK_CONTAINER).is_some_and(|l| l.loaded)
        });
        match script.sent("containers.logs").remove(0) {
            Request::ContainersLogs { id, tail, .. } => {
                assert_eq!(id, MOCK_CONTAINER);
                assert_eq!(tail, Some(LOG_TAIL), "a bounded tail, never the whole log");
            }
            other => panic!("{other:?}"),
        }
        // Looking at it reads nothing more.
        pass(&mut app, &ctx, Duration::from_millis(300));
        assert_eq!(script.count("containers.logs"), 1, "nothing follows the log");
        app.container_logs(MOCK_CONTAINER, true);
        until(&mut app, &ctx, "the log was read again", |_| script.count("containers.logs") == 2);
        match script.sent("containers.logs").remove(1) {
            Request::ContainersLogs { timestamps, .. } => assert_eq!(timestamps, Some(true)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_environment_is_names_and_a_mark_and_nothing_to_reveal() {
        let (mut app, ctx, _script) = containers_open();
        app.open_container(MOCK_CONTAINER, gui::screens::containers::TAB_ENV);
        until(&mut app, &ctx, "the container was inspected", |app| {
            app.engines.details.contains_key(MOCK_CONTAINER)
        });
        let detail = app.engines.details[MOCK_CONTAINER].clone();
        assert!(detail.env.iter().any(|v| v.secret_like), "the mock has a secret-looking name");
        let text = painted(&mut app, &ctx);
        for variable in &detail.env {
            assert!(says(&text, &variable.name), "{} is not listed: {text:?}", variable.name);
        }
        assert!(says(&text, words::docker::ENV_SECRET), "{text:?}");
        assert!(says(&text, words::docker::ENV_NOTE), "{text:?}");
        for word in ["Show", "Reveal", "•••"] {
            assert!(!text.iter().any(|t| t.contains(word)), "{word:?} suggests a value: {text:?}");
        }
    }

    // -- the terminal hand-off ----------------------------------------------------

    #[test]
    fn a_terminals_command_reaches_the_dock_exactly_as_the_daemon_gave_it() {
        let (mut app, ctx, script) = containers_open();
        // Every character a shell would do something with, in arguments
        // that must arrive as arguments.
        let argv: Vec<String> = [
            "docker",
            "--context",
            "my context",
            "exec",
            "-it",
            MOCK_CONTAINER,
            "sh",
            "-c",
            "echo \"a b\"; $(id) && `x` | y > z 'q' %PATH% ^&",
        ]
        .map(String::from)
        .into();
        let given = argv.clone();
        script.answering(move |request| match request {
            Request::ContainersTerminal { .. } => Some(Ok(Reply::Terminal(TerminalReply {
                title: "shop-db-1".into(),
                argv: given.clone(),
                cwd: None,
            }))),
            _ => None,
        });
        assert_eq!(app.terminal.tab_count(), 0);
        app.container_terminal(MOCK_CONTAINER);
        until(&mut app, &ctx, "the command came back", |app| !app.engines.handed_off.is_empty());
        match script.sent("containers.terminal").remove(0) {
            Request::ContainersTerminal { engine, id } => {
                assert_eq!(id, MOCK_CONTAINER);
                assert_eq!(engine.as_deref(), Some(MOCK_ENGINE));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(app.engines.handed_off.len(), 1);
        assert_eq!(app.engines.handed_off[0].argv, argv, "not joined, not quoted, not added to");
        assert_eq!(app.engines.handed_off[0].title, "shop-db-1");
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.terminal.tab_count(), 1, "one tab, in the dock");
        assert!(app.terminal.is_open());
        assert!(app.engines.terminal_pending.is_empty());

        // A distribution's, as the mock gives it.
        app.distro_terminal("Ubuntu");
        until(&mut app, &ctx, "the command came back", |app| app.engines.handed_off.len() == 2);
        match script.sent("wsl.terminal").remove(0) {
            Request::WslTerminal { name, user } => {
                assert_eq!(name, "Ubuntu");
                assert_eq!(user, None);
            }
            other => panic!("{other:?}"),
        }
        let expected: Vec<String> =
            ["wsl.exe", "-d", "Ubuntu", "--cd", "~"].map(String::from).into();
        assert_eq!(app.engines.handed_off[1].argv, expected);
        frame(&mut app, &ctx, WIDE);
        assert_eq!(app.terminal.tab_count(), 2);
    }

    #[test]
    fn a_terminal_that_is_refused_opens_nothing_and_says_so() {
        let (mut app, ctx, script) = containers_open();
        script.answering(|request| match request {
            Request::ContainersTerminal { .. } => {
                Some(Err(Error::Validation("The docker command is not installed.".into())))
            }
            _ => None,
        });
        app.container_terminal(MOCK_CONTAINER);
        until(&mut app, &ctx, "the refusal came back", |app| {
            app.engines.terminal_pending.is_empty() && !app.toasts.is_empty()
        });
        assert!(app.engines.handed_off.is_empty());
        assert_eq!(app.terminal.tab_count(), 0);
        let text = painted(&mut app, &ctx);
        assert!(says(&text, &words::docker::terminal_failed("shop-db-1")), "{text:?}");
        assert!(says(&text, "The docker command is not installed."), "{text:?}");
    }

    // -- freshness without waste --------------------------------------------------

    #[test]
    fn the_window_listens_for_changes_only_while_a_containers_screen_is_in_front() {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        app.go(Route::Dashboard);
        pass(&mut app, &ctx, Duration::from_millis(300));
        let base = script.handler.subscriber_count();
        assert!(!app.bridge.watching_engines());

        let settles = |app: &mut App, to: usize, what: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while script.handler.subscriber_count() != to {
                assert!(Instant::now() < deadline, "{what}: {}", script.handler.subscriber_count());
                frame(app, &ctx, WIDE);
                std::thread::sleep(Duration::from_millis(10));
            }
        };

        for route in [
            Route::Containers(ContainersPage::Containers),
            Route::Containers(ContainersPage::Images),
            Route::Container(MOCK_CONTAINER.to_string()),
            Route::Settings(SettingsSection::Containers),
        ] {
            app.go(route.clone());
            settles(&mut app, base + 1, &format!("{route:?} did not subscribe"));
            assert!(app.bridge.watching_engines());
            app.go(Route::Jobs);
            settles(&mut app, base, &format!("leaving {route:?} did not unsubscribe"));
            assert!(!app.bridge.watching_engines());
        }

        // The distributions are not on that topic, and a page of snapshots
        // reads the destinations and shows no engine.
        for route in
            [Route::Wsl(WslPage::Distributions), Route::Containers(ContainersPage::Snapshots)]
        {
            app.go(route);
            pass(&mut app, &ctx, Duration::from_millis(200));
            assert_eq!(script.handler.subscriber_count(), base);
        }

        // An announcement nobody subscribed to is not acted on.
        app.go(Route::Jobs);
        pass(&mut app, &ctx, Duration::from_millis(200));
        let before = script.total();
        script.handler.publish(StreamItem::containers_changed(MOCK_ENGINE));
        pass(&mut app, &ctx, Duration::from_millis(400));
        assert_eq!(script.total(), before, "{:?}", script.asked.lock().expect("the record"));
    }

    /// The equivalent of `an_idle_window_asks_for_no_repaints`, for a window
    /// that is on the Containers list with nothing happening on the engine:
    /// it holds its subscription, schedules nothing sooner than its
    /// half-minute look, and sends the daemon nothing in between.
    #[test]
    fn an_idle_containers_screen_asks_for_no_repaints_and_sends_nothing() {
        // The worker wakes one context; the window is drawn on another, so
        // that what a frame schedules is what the interface scheduled.
        let woken = egui::Context::default();
        let script = Scripted::new();
        let mut app = App::new_with_daemon(&woken, script.clone());
        fixtures::seed(&mut app.data);
        app.preview_mode();
        app.engines = Engines::new();
        app.engines.set_wsl_platform(true);
        if let Some(s) = &mut app.data.snapshot {
            s.active_runs.clear();
        }
        app.toasts.clear();
        app.go(Route::Containers(ContainersPage::Containers));

        let ctx = egui::Context::default();
        ctx.set_fonts(gui::theme::fonts());
        let draw = |app: &mut App| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, WIDE)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.frame(ctx));
            output.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or_default()
        };

        // Everything the screen wants is asked for and answered.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !(app.engines.loaded.iter().all(|l| *l) && !app.engines.waiting()) {
            assert!(Instant::now() < deadline, "the lists never arrived");
            draw(&mut app);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.bridge.watching_engines());

        // And then nothing: three rounds in a row in which every frame
        // sleeps for at least a second and the daemon is sent nothing.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut so_far = script.total();
        let mut quiet_rounds = 0;
        while quiet_rounds < 3 && Instant::now() < deadline {
            let mut slept = true;
            for _ in 0..IDLE_FRAMES {
                slept &= draw(&mut app) >= Duration::from_secs(1);
            }
            std::thread::sleep(Duration::from_millis(60));
            let now = script.total();
            if now == so_far && slept {
                quiet_rounds += 1;
            } else {
                quiet_rounds = 0;
                so_far = now;
            }
        }
        assert!(
            quiet_rounds >= 3,
            "a Containers screen with nothing happening went on drawing or asking: {:?}",
            script
                .asked
                .lock()
                .expect("the record")
                .iter()
                .map(Request::command)
                .collect::<Vec<_>>()
        );
        // What it sleeps until is its own next look, which is half a minute
        // away, not a frame away.
        let delay = draw(&mut app);
        assert!(delay >= Duration::from_secs(10), "{delay:?}");
        assert!(delay <= gui::engines::SAFETY, "{delay:?}");
    }

    // -- two hundred rows ---------------------------------------------------------

    #[test]
    fn two_hundred_containers_draw_only_the_rows_on_screen() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines_with(200));
        app.go(Route::Containers(ContainersPage::Containers));
        let text = painted(&mut app, &ctx);
        let rows = |text: &[String]| {
            text.iter().filter(|t| t.contains("-svc-") || t.starts_with("loose-")).count()
        };
        let drawn = rows(&text);
        assert!(drawn >= 10, "the list is empty: {text:?}");
        assert!(drawn <= 30, "{drawn} of 200 rows were laid out in an 800px window");
        assert!(says(&text, "200"), "the count is of all of them: {text:?}");

        // Fast: thirty frames in well under the time thirty frames of two
        // hundred laid-out rows would take on the slowest runner.
        let started = Instant::now();
        for _ in 0..30 {
            frame(&mut app, &ctx, WIDE);
        }
        let took = started.elapsed();
        assert!(took < Duration::from_secs(6), "thirty frames took {took:?}");

        // End goes to the last row and brings it into view.
        key(&mut app, &ctx, Key::End, Modifiers::NONE);
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "loose-197"), "the last row was not scrolled to: {text:?}");
        assert!(rows(&text) <= 30);

        // The filter looks at all two hundred, not at what is drawn.
        app.screens.containers.containers.query = "svc-123".into();
        let text = painted(&mut app, &ctx);
        assert_eq!(rows(&text), 1, "{text:?}");
        assert!(says(&text, "stack-02-svc-123-1"), "{text:?}");

        // Sorting does too.
        app.screens.containers.containers.query.clear();
        app.screens.containers.ungrouped = true;
        app.screens.containers.containers.sort = Some((0, true));
        app.screens.containers.containers.focus = None;
        key(&mut app, &ctx, Key::Home, Modifiers::NONE);
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "stack-09-svc-196-1"), "Z to A starts at the end: {text:?}");
    }

    // -- the keyboard (§15.3) -----------------------------------------------------

    #[test]
    fn the_list_is_worked_from_the_keyboard() {
        let (mut app, ctx, script) = containers_open();
        let focus = |app: &App| app.screens.containers.containers.focus.clone();

        // Down lands on the first row, then the next; Up comes back.
        key(&mut app, &ctx, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(focus(&app).as_deref(), Some(MOCK_CONTAINER));
        key(&mut app, &ctx, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(focus(&app).as_deref(), Some(MOCK_STOPPED_CONTAINER));
        key(&mut app, &ctx, Key::ArrowUp, Modifiers::NONE);
        assert_eq!(focus(&app).as_deref(), Some(MOCK_CONTAINER));
        key(&mut app, &ctx, Key::End, Modifiers::NONE);
        assert_eq!(focus(&app).as_deref(), Some(MOCK_STOPPED_CONTAINER));
        key(&mut app, &ctx, Key::Home, Modifiers::NONE);
        assert_eq!(focus(&app).as_deref(), Some(MOCK_CONTAINER));

        // Space ticks the row, Shift+Down extends, Escape clears.
        key(&mut app, &ctx, Key::Space, Modifiers::NONE);
        assert!(app.screens.containers.containers.is_ticked(MOCK_CONTAINER));
        key(&mut app, &ctx, Key::ArrowDown, Modifiers::SHIFT);
        assert_eq!(app.screens.containers.containers.ticked.len(), 2);
        key(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert!(app.screens.containers.containers.ticked.is_empty());

        // S stops what is running and starts what is not.
        key(&mut app, &ctx, Key::Home, Modifiers::NONE);
        key(&mut app, &ctx, Key::S, Modifiers::NONE);
        until(&mut app, &ctx, "S stopped the running one", |_| {
            script.count("containers.stop") == 1
        });
        until(&mut app, &ctx, "the stop was answered", |app| app.engines.busy.is_empty());
        key(&mut app, &ctx, Key::End, Modifiers::NONE);
        key(&mut app, &ctx, Key::S, Modifiers::NONE);
        until(&mut app, &ctx, "S started the stopped one", |_| {
            script.count("containers.start") == 1
        });
        match script.sent("containers.start").remove(0) {
            Request::ContainersStart { id, .. } => assert_eq!(id, MOCK_STOPPED_CONTAINER),
            other => panic!("{other:?}"),
        }
        until(&mut app, &ctx, "the start was answered", |app| app.engines.busy.is_empty());

        // Shift+R restarts a running container, and does nothing to one
        // that is not running.
        key(&mut app, &ctx, Key::R, Modifiers::SHIFT);
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.restart"), 0, "there is nothing to restart");
        key(&mut app, &ctx, Key::Home, Modifiers::NONE);
        key(&mut app, &ctx, Key::R, Modifiers::SHIFT);
        until(&mut app, &ctx, "Shift+R restarted it", |_| script.count("containers.restart") == 1);
        until(&mut app, &ctx, "the restart was answered", |app| app.engines.busy.is_empty());
        // Plain R is not restart.
        key(&mut app, &ctx, Key::R, Modifiers::NONE);
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.restart"), 1);

        // Ctrl+T asks for a terminal in the focused container.
        key(&mut app, &ctx, Key::T, Modifiers::COMMAND);
        until(&mut app, &ctx, "Ctrl+T asked for a terminal", |_| {
            script.count("containers.terminal") == 1
        });
        until(&mut app, &ctx, "the terminal opened", |app| !app.engines.handed_off.is_empty());
        // The shell has the keyboard now; give it back to the list.
        app.terminal.set_open(false);
        frame(&mut app, &ctx, WIDE);

        // A letter typed into the filter is a letter.
        let stops = script.count("containers.stop");
        ctx.memory_mut(|m| m.request_focus(egui::Id::new(("list-filter", "containers"))));
        frame(&mut app, &ctx, WIDE);
        frame_with(
            &mut app,
            &ctx,
            Modifiers::NONE,
            vec![press(Key::S, Modifiers::NONE), Event::Text("s".into())],
        );
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(
            script.count("containers.stop"),
            stops,
            "typing in the filter stopped a container"
        );
        assert_eq!(app.screens.containers.containers.query, "s");
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        app.screens.containers.containers.query.clear();
        frame(&mut app, &ctx, WIDE);

        // L opens the log; Enter opens the page.
        key(&mut app, &ctx, Key::Home, Modifiers::NONE);
        key(&mut app, &ctx, Key::L, Modifiers::NONE);
        assert_eq!(app.nav.current(), &Route::Container(MOCK_CONTAINER.to_string()));
        assert_eq!(app.screens.containers.tab, gui::screens::containers::TAB_LOGS);
        app.go(Route::Containers(ContainersPage::Containers));
        frame(&mut app, &ctx, WIDE);
        key(&mut app, &ctx, Key::Enter, Modifiers::NONE);
        assert_eq!(app.nav.current(), &Route::Container(MOCK_CONTAINER.to_string()));
        assert_eq!(app.screens.containers.tab, gui::screens::containers::TAB_OVERVIEW);
    }

    #[test]
    fn a_distribution_is_opened_and_given_a_terminal_from_the_keyboard() {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        app.go(Route::Wsl(WslPage::Distributions));
        until(&mut app, &ctx, "the distributions were listed", |app| app.engines.wsl.is_some());
        key(&mut app, &ctx, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(app.screens.wsl.list.focus.as_deref(), Some("Ubuntu"));
        key(&mut app, &ctx, Key::T, Modifiers::COMMAND);
        until(&mut app, &ctx, "Ctrl+T asked for a terminal", |_| script.count("wsl.terminal") == 1);
        until(&mut app, &ctx, "the terminal opened", |app| !app.engines.handed_off.is_empty());
        app.terminal.set_open(false);
        frame(&mut app, &ctx, WIDE);
        key(&mut app, &ctx, Key::Enter, Modifiers::NONE);
        assert_eq!(app.nav.current(), &Route::Distribution("Ubuntu".to_string()));
        let text = painted(&mut app, &ctx);
        assert!(says(&text, words::wsl::PAGE_NOTE), "{text:?}");
        // Nothing here stops or starts a distribution, and nothing says it can.
        for word in ["Stop", "Terminate", "Shut down", "Unregister", "Export"] {
            assert!(!text.iter().any(|t| t == word), "{word:?} is offered: {text:?}");
        }
    }

    // -- what is not offered ------------------------------------------------------

    #[test]
    fn nothing_the_daemon_cannot_do_is_offered() {
        let (mut app, ctx, _handler) = seeded_app();
        app.show_machine(fixtures::engines());
        let mut routes: Vec<Route> =
            ContainersPage::LISTED.iter().map(|p| Route::Containers(*p)).collect();
        routes.push(Route::Container(fixtures::CONTAINER_DEV.to_string()));
        routes.push(Route::Wsl(WslPage::Distributions));
        routes.push(Route::Distribution(fixtures::DISTRO.to_string()));
        for route in routes {
            app.go(route.clone());
            let text = painted(&mut app, &ctx);
            for word in [
                "Pause",
                "Unpause",
                "Remove",
                "Prune",
                "Pull",
                "Exec",
                "Restore…",
                "Restore snapshot",
                "Down",
            ] {
                assert!(
                    !text.iter().any(|t| t.starts_with(word)),
                    "{route:?} offers {word:?}: {text:?}"
                );
            }
        }
    }

    /// The backup settings on Settings › Containers & WSL are the background
    /// service's own: the page shows what it holds, whatever that is, and a
    /// change goes to it. It once kept a copy in the window that nothing read.
    #[test]
    fn the_backup_settings_are_the_services_and_a_change_goes_to_it() {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        app.show_machine(fixtures::engines());
        app.go(Route::Settings(SettingsSection::Containers));
        // Let what the window asks for at opening arrive first: the
        // service's settings are among it, and would replace these.
        pass(&mut app, &ctx, Duration::from_millis(300));
        // Numbers the page does not offer, as a terminal can set them.
        app.data.settings.containers.stop_timeout_secs = 45;
        app.data.settings.containers.wsl_wait_minutes = 20;
        // Tall enough that no card of the page has rows below the fold.
        let tall = |app: &mut App| {
            let size = egui::vec2(1280.0, 2400.0);
            frame(app, &ctx, size);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.frame(ctx));
            let mut text = Vec::new();
            for clipped in &output.shapes {
                collect(&clipped.shape, &mut text);
            }
            text
        };
        let text = tall(&mut app);
        assert!(says(&text, &words::containers::timeout(45)), "what is set is shown: {text:?}");
        if gui::sections::WSL_PLATFORM {
            assert!(says(&text, &words::containers::in_use_wait(20)), "{text:?}");
        }
        assert!(!text.iter().any(|t| t.contains("Not in use yet")), "{text:?}");
        // The engines listed are the ones that were found.
        for context in ["default", "desktop-linux", "podman"] {
            assert!(text.iter().any(|t| t == context), "{context}: {text:?}");
        }
        assert_eq!(script.count("settings.update"), 0, "looking at the page changes nothing");

        // A staging folder a job backs up is refused, and nothing is sent.
        let inside = app.data.jobs.iter().find_map(|j| j.sources.first()).expect("a job");
        let inside = inside.path.join("staging");
        app.choose_staging_folder(inside);
        assert!(app.screens.settings.staging_refused.is_some());
        pass(&mut app, &ctx, Duration::from_millis(200));
        assert_eq!(script.count("settings.update"), 0);

        // One that no job copies is kept by the service, with everything
        // else it holds left as it was.
        let folder = std::env::temp_dir().join("sb-staging-not-made");
        app.choose_staging_folder(folder.clone());
        let asked = script.clone();
        until(&mut app, &ctx, "the change reached the service", move |_| {
            asked.count("settings.update") > 0
        });
        let sent = script.sent("settings.update");
        let [Request::SettingsUpdate { settings }] = sent.as_slice() else {
            panic!("one update: {sent:?}")
        };
        assert_eq!(settings.containers.staging_dir.as_ref(), Some(&folder));
        assert_eq!(settings.containers.stop_timeout_secs, 45);
    }

    #[test]
    fn the_sections_render_in_every_theme_and_at_the_smallest_window() {
        let built_in = gui::themes::built_in();
        let mut routes: Vec<Route> =
            ContainersPage::ALL.iter().map(|p| Route::Containers(*p)).collect();
        routes.push(Route::Container(fixtures::CONTAINER_DEV.to_string()));
        routes.push(Route::Wsl(WslPage::Distributions));
        routes.push(Route::Distribution(fixtures::DISTRO.to_string()));
        for theme in &built_in.themes {
            let (mut app, ctx, _handler) = seeded_app();
            app.show_machine(fixtures::engines());
            app.data.settings.theme = if theme.dark {
                superbackup_core::model::Theme::Dark
            } else {
                superbackup_core::model::Theme::Light
            };
            app.look.set_mode(app.data.settings.theme).expect("a mode can be chosen");
            app.look.set_theme(&theme.id).expect("a built-in theme can be chosen");
            for route in &routes {
                app.go(route.clone());
                for tab in 0..4 {
                    app.screens.containers.tab = tab;
                    frame(&mut app, &ctx, WIDE);
                    frame(&mut app, &ctx, egui::vec2(900.0, 600.0));
                }
            }
        }
    }

    // -- sizes, and the sidebar's own words ---------------------------------------

    #[test]
    fn sizes_are_measured_only_when_asked_for() {
        let (mut app, ctx, script) = containers_open();
        app.go(Route::Containers(ContainersPage::Volumes));
        pass(&mut app, &ctx, Duration::from_millis(300));
        assert_eq!(script.count("containers.sizes"), 0, "looking at volumes measures nothing");

        script.answering(|request| match request {
            Request::ContainersSizes { engine, refresh } => {
                use superbackup_core::containers::view::{SizesView, VolumeSize};
                use superbackup_core::ipc::protocol::ContainerSizesReply;
                assert_eq!(*refresh, Some(true), "asked for, so measured now");
                Some(Ok(Reply::ContainerSizes(ContainerSizesReply {
                    engine: engine.clone().unwrap_or_default(),
                    measuring: false,
                    measured_at: Some(chrono::Utc::now()),
                    sizes: Some(SizesView {
                        layers_size: Some(437 * 1024 * 1024),
                        volumes: vec![VolumeSize {
                            name: "shop_db".into(),
                            size: Some(250_000_000),
                        }],
                        containers: Vec::new(),
                    }),
                    error: None,
                    truncated: false,
                })))
            }
            _ => None,
        });
        app.measure_sizes();
        assert!(app.engines.sizes.measuring);
        until(&mut app, &ctx, "the sizes arrived", |app| !app.engines.sizes.measuring);
        assert_eq!(script.count("containers.sizes"), 1);
        match script.sent("containers.sizes").remove(0) {
            Request::ContainersSizes { engine, .. } => {
                assert_eq!(engine.as_deref(), Some(MOCK_ENGINE));
            }
            other => panic!("{other:?}"),
        }
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "238 MB"), "the volume's new size: {text:?}");
        assert!(says(&text, words::docker::MEASURE_AGAIN), "{text:?}");
        // And it is not measured again by waiting.
        pass(&mut app, &ctx, Duration::from_millis(300));
        assert_eq!(script.count("containers.sizes"), 1);
    }

    #[test]
    fn a_refusal_is_not_called_off_and_a_blind_service_is_not_called_an_absence() {
        let (mut app, ctx, _handler) = seeded_app();
        let mut machine = fixtures::engines_off();
        for engine in &mut machine.engines {
            engine.summary.status = EngineStatus::PermissionDenied;
        }
        app.show_machine(machine);
        let text = shows(&mut app, &ctx, Route::Dashboard);
        assert!(text.iter().any(|t| t == words::nav::CHIP_REFUSED), "the group's chip: {text:?}");
        assert!(says(&text, words::engine::REFUSED_SHORT), "the card: {text:?}");
        assert!(says(&text, words::engine::NOT_ALLOWED), "the card's hint: {text:?}");
        assert!(says(&text, "refused the connection"), "the status bar: {text:?}");
        assert!(!says(&text, words::engine::START_IT), "starting it changes nothing: {text:?}");
        assert!(!says(&text, "· not running"), "{text:?}");

        let mut machine = Engines::frozen();
        machine.service_account = true;
        app.show_machine(machine);
        let text = shows(&mut app, &ctx, Route::Dashboard);
        assert!(says(&text, words::engine::UNSEEN_SHORT), "{text:?}");
        assert!(!says(&text, words::engine::NO_ENGINE_SHORT), "{text:?}");
    }
    // -- backing up containers and distributions from the window ----------------

    use gui::copy_sections::backup as say;
    use gui::screens::backup::{self, PlanView};
    use superbackup_core::containers::plan::{Consistency, ContainerOverride, Selector};
    use superbackup_core::ipc::protocol::{SnapshotInfo, SnapshotsReply};
    use superbackup_core::model::{ContainerSource, JobContent, WhenRunning, WslSource};

    /// Everything painted, with where it is.
    fn placed(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
        fn walk(shape: &egui::Shape, into: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(text) => into.push((
                    text.galley.text().to_string(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, into)),
                _ => {}
            }
        }
        frame(app, ctx, WIDE);
        let output = frame_with(app, ctx, Modifiers::NONE, Vec::new());
        let mut out = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    /// Click the first thing on screen whose text is exactly `label`, as a
    /// mouse would: move, press, release, each in its own frame.
    fn click(app: &mut App, ctx: &egui::Context, label: &str) {
        let at = placed(app, ctx)
            .into_iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("nothing on screen says {label:?}"))
            .1
            .center();
        click_at(app, ctx, at);
    }

    /// Click the `label` that is on the same line as `beside`: a word that
    /// is also a row of the sidebar is told apart by where it is.
    fn click_beside(app: &mut App, ctx: &egui::Context, label: &str, beside: &str) {
        let all = placed(app, ctx);
        let line = all
            .iter()
            .find(|(text, _)| text == beside)
            .unwrap_or_else(|| panic!("nothing on screen says {beside:?}"))
            .1
            .center()
            .y;
        let at = all
            .iter()
            .find(|(text, rect)| text == label && (rect.center().y - line).abs() < 6.0)
            .unwrap_or_else(|| panic!("nothing beside {beside:?} says {label:?}"))
            .1
            .center();
        click_at(app, ctx, at);
    }

    fn click_at(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame_with(app, ctx, Modifiers::NONE, vec![Event::PointerMoved(at)]);
        frame_with(app, ctx, Modifiers::NONE, vec![button(true)]);
        frame_with(app, ctx, Modifiers::NONE, vec![button(false)]);
        frame(app, ctx, WIDE);
    }

    /// The sources every `containers.backup_plan` so far was asked about.
    fn plans_asked(script: &Scripted) -> Vec<ContainerSource> {
        script
            .sent("containers.backup_plan")
            .into_iter()
            .map(|request| match request {
                Request::ContainersBackupPlan { job: None, source: Some(source) } => *source,
                other => panic!("a plan for a sheet is asked with a source and no job: {other:?}"),
            })
            .collect()
    }

    fn wsl_plans_asked(script: &Scripted) -> Vec<WslSource> {
        script
            .sent("wsl.backup_plan")
            .into_iter()
            .map(|request| match request {
                Request::WslBackupPlan { job: None, source: Some(source) } => *source,
                other => panic!("a plan for a sheet is asked with a source and no job: {other:?}"),
            })
            .collect()
    }

    fn sheet(app: &App) -> &backup::Sheet {
        app.screens.backup.sheet.as_ref().expect("a sheet is open")
    }

    /// The sheet has the daemon's answer about exactly what it shows.
    fn planned(app: &App) -> bool {
        app.screens
            .backup
            .sheet
            .as_ref()
            .is_some_and(|sheet| matches!(sheet.plan.view(Some(&sheet.subject())), PlanView::Is(_)))
    }

    /// The containers sheet, open for the mock's `shop-db-1`, with its plan.
    fn sheet_open() -> (App, egui::Context, Arc<Scripted>) {
        let (mut app, ctx, script) = containers_open();
        app.back_up_containers(vec!["shop-db-1".to_string()]);
        until(&mut app, &ctx, "the plan arrived", planned);
        (app, ctx, script)
    }

    #[test]
    fn the_sheet_asks_what_a_run_would_do_about_exactly_what_it_shows() {
        let (mut app, ctx, script) = sheet_open();
        let shown = sheet(&app).containers.clone();
        assert_eq!(shown.engine.endpoint, MOCK_ENGINE);
        assert_eq!(shown.select, vec![Selector::Container("shop-db-1".to_string())]);
        assert_eq!(plans_asked(&script), vec![shown.clone()], "asked once, about what is shown");

        // What it says is the daemon's answer: the mock's downtime.
        let text = painted(&mut app, &ctx);
        assert!(says(&text, say::PLAN), "{text:?}");
        assert!(says(&text, &say::down_between("5s", "36s")), "{text:?}");
        assert!(says(&text, "shop-db-1"), "{text:?}");

        // Left alone, it is not asked again.
        pass(&mut app, &ctx, backup::DEBOUNCE + Duration::from_millis(300));
        assert_eq!(script.count("containers.backup_plan"), 1);

        // A choice that changes the plan asks again, about the new choice;
        // two changes one after the other are one question.
        key(&mut app, &ctx, Key::Num3, Modifiers::ALT);
        key(&mut app, &ctx, Key::Num2, Modifiers::ALT);
        assert_eq!(sheet(&app).containers.consistency, Consistency::Pause);
        assert!(!planned(&app), "an answer about the old choice is not shown beside the new one");
        until(&mut app, &ctx, "the plan was asked again", planned);
        let asked = plans_asked(&script);
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert_eq!(asked[1], sheet(&app).containers);
        assert_eq!(asked[1].consistency, Consistency::Pause);
        assert_eq!(script.count("job.create"), 0, "looking made nothing");
    }

    #[test]
    fn a_refusal_blocks_create_and_is_said_in_the_daemons_words() {
        const WHY: &str = "This backup needs 1.4 GB free in the staging folder and 1.1 GB is \
                           available. Nothing was stopped.";
        let (mut app, ctx, script) = containers_open();
        script.answering(|request| match request {
            Request::ContainersBackupPlan { .. } => {
                let mut plan = fixtures::containers_plan();
                plan.refusal = Some(WHY.to_string());
                Some(Ok(Reply::ContainerBackupPlan(plan)))
            }
            _ => None,
        });
        app.back_up_containers(vec!["shop-db-1".to_string()]);
        until(&mut app, &ctx, "the plan arrived", planned);
        if let Some(sheet) = &mut app.screens.backup.sheet {
            sheet.step = 1;
            sheet.destinations = vec![fixtures::DEST_LOCAL];
        }
        let text = painted(&mut app, &ctx);
        assert!(says(&text, say::REFUSED), "{text:?}");
        assert!(
            text.iter().any(|t| t.replace('\n', " ").contains("needs 1.4 GB free in the staging")),
            "the daemon's sentence: {text:?}"
        );
        assert_eq!(app.backup_blocked().as_deref(), Some(say::REFUSED_SHORT));

        // Neither the keys nor the buttons make the job.
        key(&mut app, &ctx, Key::Enter, Modifiers::COMMAND);
        key(&mut app, &ctx, Key::Enter, Modifiers::NONE);
        app.backup_create(true);
        app.backup_create(false);
        pass(&mut app, &ctx, Duration::from_millis(300));
        assert_eq!(script.count("job.create"), 0);
        assert!(app.screens.backup.sheet.is_some(), "and the sheet is still there to change");
    }

    #[test]
    fn create_and_back_up_now_makes_one_job_of_what_is_shown_and_then_runs_it() {
        let (mut app, ctx, script) = sheet_open();
        // Enter is the primary button: on to where and when.
        key(&mut app, &ctx, Key::Enter, Modifiers::NONE);
        assert_eq!(sheet(&app).step, 1);
        // Nothing is ticked for the person: there is more than one place it
        // could go. With nothing ticked, the primary button does nothing.
        assert!(sheet(&app).destinations.is_empty());
        key(&mut app, &ctx, Key::Enter, Modifiers::COMMAND);
        pass(&mut app, &ctx, Duration::from_millis(200));
        assert_eq!(script.count("job.create"), 0);

        click(&mut app, &ctx, "Local repo");
        assert_eq!(sheet(&app).destinations, vec![fixtures::DEST_LOCAL]);
        let shown = sheet(&app).containers.clone();
        let name = sheet(&app).name.clone();
        assert!(!name.is_empty(), "a name is proposed");

        // Ctrl+Enter is the primary button from anywhere.
        key(&mut app, &ctx, Key::Enter, Modifiers::COMMAND);
        until(&mut app, &ctx, "the job was run", |_| script.count("job.run") == 1);
        pass(&mut app, &ctx, Duration::from_millis(300));

        let created = script.sent("job.create");
        assert_eq!(created.len(), 1, "exactly one job is made");
        let Request::JobCreate { job } = &created[0] else { panic!("{created:?}") };
        assert_eq!(job.content, JobContent::Containers);
        assert_eq!(job.containers.as_ref(), Some(&shown));
        assert!(job.wsl.is_none() && job.sources.is_empty());
        assert_eq!(job.name, name);
        assert_eq!(job.destination_ids, vec![fixtures::DEST_LOCAL]);

        // The run is of the job the daemon made, and comes after it.
        let made = match app.nav.current() {
            Route::JobDetail(id) => *id,
            other => panic!("the new job's page is shown, not {other:?}"),
        };
        let runs = script.sent("job.run");
        assert_eq!(runs.len(), 1);
        match &runs[0] {
            Request::JobRun { job, dry_run } => {
                assert_eq!(job, &made.to_string());
                assert!(!dry_run);
            }
            other => panic!("{other:?}"),
        }
        let order: Vec<&str> = script
            .asked
            .lock()
            .expect("the record")
            .iter()
            .map(|r| r.command())
            .filter(|c| matches!(*c, "job.create" | "job.run"))
            .collect();
        assert_eq!(order, ["job.create", "job.run"]);
        assert!(app.screens.backup.sheet.is_none(), "the sheet closed");
    }

    #[test]
    fn create_job_alone_runs_nothing() {
        let (mut app, ctx, script) = sheet_open();
        if let Some(sheet) = &mut app.screens.backup.sheet {
            sheet.step = 1;
            sheet.destinations = vec![fixtures::DEST_S3];
        }
        frame(&mut app, &ctx, WIDE);
        click(&mut app, &ctx, say::CREATE);
        until(&mut app, &ctx, "the job was made", |app| app.screens.backup.sheet.is_none());
        pass(&mut app, &ctx, Duration::from_millis(300));
        assert_eq!(script.count("job.create"), 1);
        assert_eq!(script.count("job.run"), 0, "nothing runs that was not asked to");
    }

    #[test]
    fn a_plain_folder_cannot_be_chosen_and_says_why() {
        let (mut app, ctx, script) = sheet_open();
        if let Some(sheet) = &mut app.screens.backup.sheet {
            sheet.step = 1;
        }
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "Desktop mirror"), "{text:?}");
        assert!(says(&text, say::PLAIN_REFUSED), "{text:?}");

        // Clicking it ticks nothing.
        click(&mut app, &ctx, "Desktop mirror");
        assert!(sheet(&app).destinations.is_empty());
        // And one put there some other way is not sent to be refused.
        if let Some(sheet) = &mut app.screens.backup.sheet {
            sheet.destinations = vec![fixtures::DEST_MIRROR];
        }
        assert_eq!(app.backup_blocked().as_deref(), Some(say::PLAIN_REFUSED));
        app.backup_create(false);
        pass(&mut app, &ctx, Duration::from_millis(200));
        assert_eq!(script.count("job.create"), 0);
    }

    #[test]
    fn the_sheets_keys_are_the_specifications() {
        // Esc cancels, and makes nothing.
        let (mut app, ctx, script) = sheet_open();
        key(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert!(app.screens.backup.sheet.is_none());
        assert_eq!(*app.nav.current(), Route::Containers(ContainersPage::Containers));
        assert_eq!(script.count("job.create"), 0);

        // B on the list opens it for the row under the cursor.
        key(&mut app, &ctx, Key::ArrowDown, Modifiers::NONE);
        key(&mut app, &ctx, Key::B, Modifiers::NONE);
        assert!(app.screens.backup.sheet.is_some(), "B backs up the focused row");
        assert_eq!(sheet(&app).containers.select.len(), 1);

        // Alt+1…3 pick how volumes are copied, in the order they are drawn.
        for (number, expected) in [
            (Key::Num3, Consistency::Live),
            (Key::Num2, Consistency::Pause),
            (Key::Num1, Consistency::Stop),
        ] {
            key(&mut app, &ctx, number, Modifiers::ALT);
            assert_eq!(sheet(&app).containers.consistency, expected);
        }
        assert_eq!(sheet(&app).step, 0, "picking is not continuing");

        // Enter is the primary button; on the second step Alt+1…3 pick the
        // schedule, and Esc still cancels.
        key(&mut app, &ctx, Key::Enter, Modifiers::NONE);
        assert_eq!(sheet(&app).step, 1);
        key(&mut app, &ctx, Key::Num1, Modifiers::ALT);
        assert_eq!(sheet(&app).schedule, 0);
        key(&mut app, &ctx, Key::Num3, Modifiers::ALT);
        assert_eq!(sheet(&app).schedule, 2);
        key(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert!(app.screens.backup.sheet.is_none());
        assert_eq!(script.count("job.create"), 0);
    }

    #[test]
    fn a_project_and_volumes_on_their_own_are_asked_about_as_such() {
        let (mut app, ctx, script) = containers_open();
        app.back_up_project("shop");
        until(&mut app, &ctx, "the plan arrived", planned);
        assert_eq!(
            sheet(&app).containers.select,
            vec![Selector::ComposeProject("shop".to_string())]
        );
        assert_eq!(plans_asked(&script).last(), Some(&sheet(&app).containers));
        app.backup_cancel();

        app.back_up_volumes(vec!["shop_db".to_string()]);
        until(&mut app, &ctx, "the plan arrived", planned);
        let shown = sheet(&app).containers.clone();
        assert!(shown.select.is_empty());
        assert_eq!(shown.extra_volumes, vec!["shop_db".to_string()]);
        assert_eq!(plans_asked(&script).last(), Some(&shown));
    }

    #[test]
    fn the_distribution_sheet_asks_about_and_makes_a_whole_distribution_job() {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        app.go(Route::Wsl(WslPage::Distributions));
        frame(&mut app, &ctx, WIDE);
        app.back_up_distribution(Some("Ubuntu"));
        until(&mut app, &ctx, "the plan arrived", planned);
        let shown = sheet(&app).wsl.clone();
        assert_eq!(shown.distro, "Ubuntu");
        assert_eq!(wsl_plans_asked(&script), vec![shown.clone()]);
        let text = painted(&mut app, &ctx);
        assert!(
            text.iter().any(|t| t.replace('\n', " ").contains("A scheduled run waits up to 30")),
            "the daemon's sentence: {text:?}"
        );
        assert!(!says(&text, "folders inside"), "only the whole distribution exists: {text:?}");

        // Alt+1…3 pick what a scheduled run does when it is in use, and the
        // plan is asked again about that.
        key(&mut app, &ctx, Key::Num3, Modifiers::ALT);
        assert_eq!(sheet(&app).wsl.when_running, WhenRunning::Skip);
        until(&mut app, &ctx, "the plan was asked again", planned);
        let asked = wsl_plans_asked(&script);
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[1].when_running, WhenRunning::Skip);

        click(&mut app, &ctx, "Local repo");
        let shown = sheet(&app).wsl.clone();
        click(&mut app, &ctx, say::CREATE);
        until(&mut app, &ctx, "the job was made", |app| app.screens.backup.sheet.is_none());
        pass(&mut app, &ctx, Duration::from_millis(300));
        let created = script.sent("job.create");
        assert_eq!(created.len(), 1);
        let Request::JobCreate { job } = &created[0] else { panic!("{created:?}") };
        assert_eq!(job.content, JobContent::Wsl);
        assert_eq!(job.wsl.as_ref(), Some(&shown));
        assert!(job.containers.is_none() && job.sources.is_empty());
        assert_eq!(job.destination_ids, vec![fixtures::DEST_LOCAL]);
        assert_eq!(script.count("job.run"), 0);
    }

    /// The sheet, open and left alone, is as quiet as the list under it: it
    /// asked its one question, and then schedules nothing and sends nothing.
    #[test]
    fn an_open_sheet_left_alone_asks_for_no_repaints_and_sends_nothing() {
        let woken = egui::Context::default();
        let script = Scripted::new();
        let mut app = App::new_with_daemon(&woken, script.clone());
        fixtures::seed(&mut app.data);
        app.preview_mode();
        app.engines = Engines::new();
        app.engines.set_wsl_platform(true);
        if let Some(s) = &mut app.data.snapshot {
            s.active_runs.clear();
        }
        app.toasts.clear();
        app.go(Route::Containers(ContainersPage::Containers));

        let ctx = egui::Context::default();
        ctx.set_fonts(gui::theme::fonts());
        let draw = |app: &mut App| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, WIDE)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.frame(ctx));
            output.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or_default()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !(app.engines.loaded.iter().all(|l| *l) && !app.engines.waiting()) {
            assert!(Instant::now() < deadline, "the lists never arrived");
            draw(&mut app);
            std::thread::sleep(Duration::from_millis(10));
        }
        app.back_up_containers(vec!["shop-db-1".to_string()]);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !planned(&app) {
            assert!(Instant::now() < deadline, "the plan never arrived");
            draw(&mut app);
            std::thread::sleep(Duration::from_millis(10));
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut so_far = script.total();
        let mut quiet_rounds = 0;
        while quiet_rounds < 3 && Instant::now() < deadline {
            let mut slept = true;
            for _ in 0..IDLE_FRAMES {
                slept &= draw(&mut app) >= Duration::from_secs(1);
            }
            std::thread::sleep(Duration::from_millis(60));
            let now = script.total();
            if now == so_far && slept {
                quiet_rounds += 1;
            } else {
                quiet_rounds = 0;
                so_far = now;
            }
        }
        assert_eq!(quiet_rounds, 3, "an open sheet kept the window awake or kept asking");
        assert_eq!(script.count("containers.backup_plan"), 1);
    }

    // -- the job editor, for these two kinds ----------------------------------

    /// The editor on one of the fixture's container or WSL jobs.
    fn editing(job: uuid::Uuid) -> (App, egui::Context, Arc<Scripted>) {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        app.show_machine(fixtures::engines());
        fixtures::add_container_jobs(&mut app.data);
        // Something only a terminal can set, to see that an edit keeps it.
        if let Some(source) = app
            .data
            .jobs
            .iter_mut()
            .find(|j| j.id == fixtures::JOB_CONTAINERS)
            .and_then(|j| j.containers.as_mut())
        {
            source.overrides.insert(
                "proxyman/haproxy/1".to_string(),
                ContainerOverride {
                    consistency: Some(Consistency::Live),
                    images: None,
                    skip_volumes: vec!["proxyman_haproxy-run".to_string()],
                },
            );
        }
        app.go(Route::JobEditor(job));
        frame(&mut app, &ctx, WIDE);
        frame(&mut app, &ctx, WIDE);
        assert!(app.screens.job_editor.draft.is_some(), "the editor loaded the job");
        assert!(!app.screens.job_editor.dirty(), "and a job just opened has no changes");
        (app, ctx, script)
    }

    fn updated(script: &Scripted) -> Vec<superbackup_core::model::Job> {
        script
            .sent("job.update")
            .into_iter()
            .map(|request| match request {
                Request::JobUpdate { job } => *job,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_containers_job_is_edited_where_it_is_and_saved_whole() {
        let (mut app, ctx, script) = editing(fixtures::JOB_CONTAINERS);
        let original = app
            .data
            .jobs
            .iter()
            .find(|j| j.id == fixtures::JOB_CONTAINERS)
            .cloned()
            .expect("the fixture job");
        let text = painted(&mut app, &ctx);
        assert!(says(&text, &say::editor_engine("desktop-linux")), "which engine: {text:?}");
        assert!(says(&text, say::WHICH), "what it covers is edited here: {text:?}");
        assert!(!says(&text, "superbackup job edit"), "not sent to a terminal: {text:?}");
        assert!(!app.screens.job_editor.dirty(), "drawing the editor changed nothing");

        // The plan beside it is about what the editor shows.
        until(&mut app, &ctx, "the plan was asked", |_| {
            script.count("containers.backup_plan") == 1
        });
        assert_eq!(plans_asked(&script)[0], original.containers.clone().expect("a source"));

        // Change how volumes are copied, and how long a container is given.
        {
            let draft = app.screens.job_editor.draft.as_mut().expect("open");
            let source = draft.containers.as_mut().expect("a containers job");
            source.consistency = Consistency::Pause;
            source.stop_timeout_secs = 45;
        }
        frame(&mut app, &ctx, WIDE);
        assert_eq!(
            app.screens.job_editor.dirty_sections(),
            vec![gui::screens::job_editor::SOURCES]
        );
        let text = painted(&mut app, &ctx);
        assert!(says(&text, gui::copy_choosers::job::changed::COVERS), "{text:?}");
        until(&mut app, &ctx, "the plan was asked about the change", |_| {
            script.count("containers.backup_plan") == 2
        });
        assert_eq!(plans_asked(&script)[1].consistency, Consistency::Pause);

        // Ctrl+S saves: one update, the whole job, with what was not edited.
        key(&mut app, &ctx, Key::S, Modifiers::COMMAND);
        until(&mut app, &ctx, "the job was saved", |_| script.count("job.update") == 1);
        pass(&mut app, &ctx, Duration::from_millis(200));
        let sent = updated(&script);
        assert_eq!(sent.len(), 1);
        let mut expected = original.clone();
        if let Some(source) = expected.containers.as_mut() {
            source.consistency = Consistency::Pause;
            source.stop_timeout_secs = 45;
        }
        assert_eq!(
            serde_json::to_value(&sent[0]).expect("json"),
            serde_json::to_value(&expected).expect("json"),
            "only what was edited changed"
        );
        let kept = sent[0].containers.as_ref().expect("an edit dropped what the job covers");
        assert_eq!(kept.overrides.len(), 1, "what only a terminal sets rides along");
        assert_eq!(script.count("job.create"), 0);
    }

    #[test]
    fn renaming_a_containers_job_keeps_what_it_covers() {
        let (mut app, ctx, script) = editing(fixtures::JOB_CONTAINERS);
        let covers = app.screens.job_editor.draft.as_ref().and_then(|d| d.containers.clone());
        app.screens.job_editor.draft.as_mut().expect("open").name = "Proxyman, renamed".into();
        // Walk the sections and come back: none of them drops it either.
        key(&mut app, &ctx, Key::ArrowDown, Modifiers::COMMAND);
        assert_eq!(app.screens.job_editor.tab, gui::screens::job_editor::DESTINATIONS);
        key(&mut app, &ctx, Key::ArrowUp, Modifiers::COMMAND);
        assert_eq!(app.screens.job_editor.tab, gui::screens::job_editor::SOURCES);
        key(&mut app, &ctx, Key::S, Modifiers::COMMAND);
        until(&mut app, &ctx, "the job was saved", |_| script.count("job.update") == 1);
        let sent = updated(&script);
        assert_eq!(sent[0].name, "Proxyman, renamed");
        assert_eq!(sent[0].content, JobContent::Containers);
        assert!(covers.is_some());
        assert_eq!(sent[0].containers, covers, "an edit dropped what the job covers");
    }

    #[test]
    fn a_wsl_job_is_edited_where_it_is_and_saved_whole() {
        let (mut app, ctx, script) = editing(fixtures::JOB_WSL);
        let original = fixtures::wsl_source();
        until(&mut app, &ctx, "the plan was asked", |_| script.count("wsl.backup_plan") == 1);
        assert_eq!(wsl_plans_asked(&script)[0], original);
        let text = painted(&mut app, &ctx);
        assert!(says(&text, say::WHAT_WSL), "{text:?}");
        assert!(!says(&text, "superbackup job edit"), "not sent to a terminal: {text:?}");
        {
            let draft = app.screens.job_editor.draft.as_mut().expect("open");
            let source = draft.wsl.as_mut().expect("a WSL job");
            source.wait_minutes = 10;
            source.start_again = false;
        }
        frame(&mut app, &ctx, WIDE);
        assert!(app.screens.job_editor.dirty());
        key(&mut app, &ctx, Key::S, Modifiers::COMMAND);
        until(&mut app, &ctx, "the job was saved", |_| script.count("job.update") == 1);
        let sent = updated(&script);
        let saved = sent[0].wsl.as_ref().expect("an edit dropped what the job covers");
        assert_eq!(saved.distro, original.distro);
        assert_eq!(saved.when_running, original.when_running);
        assert_eq!((saved.wait_minutes, saved.start_again), (10, false));
        assert_eq!(sent[0].content, JobContent::Wsl);
        assert!(sent[0].containers.is_none());
    }

    // -- the jobs list ----------------------------------------------------------

    /// The column is 172 points wide where there is room and 88 where there
    /// is not, and there is not in a window of the size the application
    /// opens at. Dropped there, the list would say what a job backs up only
    /// to someone who had made the window wider.
    #[test]
    fn the_jobs_list_says_what_each_job_backs_up_at_the_size_the_window_opens_at() {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        fixtures::add_container_jobs(&mut app.data);
        app.go(Route::Jobs);
        let opens_at = egui::vec2(1100.0, 720.0);
        let mut text = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, opens_at)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.frame(ctx));
            text.clear();
            for clipped in &output.shapes {
                collect(&clipped.shape, &mut text);
            }
        }
        assert!(says(&text, say::COL_BACKS_UP), "{text:?}");
        // The icon says the kind there, and the words say which.
        assert!(text.iter().any(|t| t == "2 folders"), "{text:?}");
        assert!(text.iter().any(|t| t == "proxyman"), "{text:?}");
        assert!(!says(&text, &say::backs_up(say::TYPE_CONTAINERS, "proxyman")), "{text:?}");
    }

    #[test]
    fn the_jobs_list_says_what_each_job_backs_up_and_filters_by_kind() {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        app.go(Route::Jobs);
        // The pills, as they stand on their line. The words on them are
        // also rows of the sidebar, so they are told apart by where they
        // are: beside `All`.
        let pills = |app: &mut App| -> Vec<String> {
            let all = placed(app, &ctx);
            let Some(first) =
                all.iter().find(|(text, _)| text == say::TYPE_ALL).map(|(_, r)| r.center())
            else {
                return Vec::new();
            };
            let mut row: Vec<(f32, String)> = all
                .iter()
                .filter(|(text, rect)| {
                    (rect.center().y - first.y).abs() < 6.0
                        && rect.center().x >= first.x
                        && !text.chars().all(|c| c.is_ascii_digit())
                })
                .map(|(text, rect)| (rect.min.x, text.clone()))
                .collect();
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            row.into_iter().map(|(_, text)| text).collect()
        };

        // Only folder jobs: nothing to filter by, so no pills.
        let text = painted(&mut app, &ctx);
        assert!(says(&text, say::COL_BACKS_UP), "{text:?}");
        assert!(says(&text, &say::backs_up(say::TYPE_FOLDERS, "2 folders")), "{text:?}");
        assert_eq!(pills(&mut app), Vec::<String>::new());

        fixtures::add_container_jobs(&mut app.data);
        let text = painted(&mut app, &ctx);
        assert!(says(&text, &say::backs_up(say::TYPE_CONTAINERS, "proxyman")), "{text:?}");
        assert!(says(&text, &say::backs_up(say::TYPE_WSL, "proxyman-dev")), "{text:?}");
        // One for each kind that exists, and none for the kinds that do not.
        assert_eq!(
            pills(&mut app),
            [say::TYPE_ALL, say::TYPE_FOLDERS, say::TYPE_CONTAINERS, say::TYPE_WSL]
        );

        // "Containers" is also a row of the sidebar once an engine is found.
        click_beside(&mut app, &ctx, say::TYPE_CONTAINERS, say::TYPE_ALL);
        assert_eq!(*app.nav.current(), Route::Jobs);
        assert_eq!(app.screens.jobs.kind, Some(JobContent::Containers));
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "Proxyman stack"), "{text:?}");
        assert!(!says(&text, "Documents") && !says(&text, "proxyman-dev (WSL)"), "{text:?}");

        // The last job of the chosen kind goes: the filter goes with it.
        app.data.jobs.retain(|j| j.content != JobContent::Containers);
        let text = painted(&mut app, &ctx);
        assert_eq!(app.screens.jobs.kind, None);
        assert!(says(&text, "Documents"), "{text:?}");
    }

    // -- a run -------------------------------------------------------------------

    #[test]
    fn a_containers_run_says_its_step_and_what_is_down_for_it() {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        fixtures::add_container_jobs(&mut app.data);
        if let Some(snapshot) = &mut app.data.snapshot {
            snapshot.active_runs = vec![fixtures::containers_run()];
        }
        let mut events = fixtures::containers_run_events();
        events.append(&mut app.data.events);
        app.data.events = events;

        let step = say::step(say::phase("volumes").expect("a phase the daemon sends"));
        for route in [Route::Dashboard, Route::JobDetail(fixtures::JOB_CONTAINERS)] {
            app.go(route.clone());
            let text = painted(&mut app, &ctx);
            assert!(says(&text, &step), "{route:?}: {text:?}");
            assert!(says(&text, "Copying the volume proxyman_data"), "{route:?}: {text:?}");
            assert!(says(&text, &say::down_now("proxyman-dev-1")), "{route:?}: {text:?}");
            assert!(!says(&text, "Scanning"), "nothing is scanned: {text:?}");
            assert!(!says(&text, gui::copy::state::ESTIMATING), "{text:?}");
        }

        // Started again: the banner goes.
        app.data.events.insert(
            0,
            superbackup_core::state::Event::info(
                "containers.resumed",
                "proxyman-dev-1 is running again.",
            )
            .with_job(fixtures::JOB_CONTAINERS)
            .with_run(fixtures::RUN_CONTAINERS)
            .with_field("name", "proxyman-dev-1"),
        );
        let text = painted(&mut app, &ctx);
        assert!(!says(&text, &say::down_now("proxyman-dev-1")), "{text:?}");

        // Every phase the daemon sends has words.
        for phase in
            ["preflight", "record", "images", "quiesce", "volumes", "resume", "manifest", "export"]
        {
            assert!(say::phase(phase).is_some(), "{phase} has no words");
        }
    }

    #[test]
    fn something_a_backup_left_stopped_is_said_on_every_screen_until_it_is_started() {
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        let event = fixtures::left_stopped_event();
        let message = event.message.clone();
        app.data.events.insert(0, event);
        let title = say::left_stopped("pg-scratch");
        for route in [Route::Dashboard, Route::Jobs, Route::Activity, Route::Destinations] {
            app.go(route.clone());
            let text = painted(&mut app, &ctx);
            assert!(says(&text, &title), "{route:?}: {text:?}");
            assert!(
                text.iter().any(|t| t.replace('\n', " ").contains("could not be started again")),
                "the daemon's own sentence, {message:?}: {text:?}"
            );
        }

        // Dismissed, it is gone; said again by the daemon, it is back.
        click(&mut app, &ctx, say::LEFT_STOPPED_DISMISS);
        let text = painted(&mut app, &ctx);
        assert!(!says(&text, &title), "{text:?}");
        app.data.events.insert(0, fixtures::left_stopped_event());
        let text = painted(&mut app, &ctx);
        assert!(says(&text, &title), "{text:?}");

        // Started again, by anyone: nothing is left to say.
        app.data.events.insert(
            0,
            superbackup_core::state::Event::warn(
                "containers.resumed",
                "pg-scratch was started again.",
            )
            .with_field("name", "pg-scratch"),
        );
        let text = painted(&mut app, &ctx);
        assert!(!says(&text, &title), "{text:?}");
    }

    // -- snapshots ------------------------------------------------------------------

    #[test]
    fn the_snapshots_pages_list_what_these_jobs_made_with_a_restore_on_each_row() {
        let script = Scripted::new();
        script.answering(|request| match request {
            Request::SnapshotList { destination, job, .. } => {
                let destination = uuid::Uuid::parse_str(destination).expect("an id");
                let job = job.as_deref().and_then(|j| uuid::Uuid::parse_str(j).ok());
                let wsl = job == Some(fixtures::JOB_WSL);
                Some(Ok(Reply::Snapshots(SnapshotsReply {
                    snapshots: vec![SnapshotInfo {
                        id: "k1f0c".into(),
                        destination_id: destination,
                        job_id: job,
                        created_at: chrono::Utc::now() - chrono::Duration::hours(3),
                        source_path: "staging".into(),
                        file_count: Some(12),
                        total_bytes: Some(1_300_000_000),
                        incomplete: false,
                        tags: if wsl {
                            vec![
                                "tag:superbackup-kind=wsl".into(),
                                "tag:superbackup-distros=proxyman-dev".into(),
                            ]
                        } else {
                            vec![
                                "tag:superbackup-kind=containers".into(),
                                "tag:superbackup-count=2".into(),
                                "tag:superbackup-containers=proxyman/dev,proxyman/haproxy".into(),
                            ]
                        },
                    }],
                })))
            }
            _ => None,
        });
        let (mut app, ctx) = window(script.clone());

        // No job of the kind: the page says so, and reads nothing.
        app.go(Route::Containers(ContainersPage::Snapshots));
        let text = painted(&mut app, &ctx);
        assert!(says(&text, say::SNAPSHOTS_NO_JOB_CONTAINERS), "{text:?}");
        app.go(Route::Wsl(WslPage::Snapshots));
        let text = painted(&mut app, &ctx);
        assert!(says(&text, say::SNAPSHOTS_NO_JOB_WSL), "{text:?}");
        assert_eq!(script.count("snapshot.list"), 0);

        // With the jobs: each of the job's repositories is asked once, for
        // that job only.
        fixtures::add_container_jobs(&mut app.data);
        app.go(Route::Containers(ContainersPage::Snapshots));
        until(&mut app, &ctx, "the snapshots were listed", |app| {
            app.screens.backup.snapshots.rows.len() == 2 && !app.screens.backup.snapshots.reading()
        });
        let asked = script.sent("snapshot.list");
        assert_eq!(asked.len(), 2, "{asked:?}");
        for request in &asked {
            let Request::SnapshotList { job, .. } = request else { panic!("{request:?}") };
            assert_eq!(job.as_deref(), Some(fixtures::JOB_CONTAINERS.to_string().as_str()));
        }
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "Proxyman stack"), "{text:?}");
        assert!(says(&text, "Local repo") && says(&text, "StorJ offsite"), "{text:?}");
        // What it holds, shortened in the middle where the column is too
        // narrow for all of it: the count and the last name are kept.
        let holds = say::holds_containers("2", "proxyman/dev, proxyman/haproxy");
        assert!(
            text.iter().any(|t| *t == holds
                || (t.starts_with("2 containers: ") && t.ends_with("proxyman/haproxy"))),
            "{text:?}"
        );
        assert!(says(&text, &gui::format::bytes(1_300_000_000)), "{text:?}");
        assert!(says(&text, say::SNAPSHOTS_RESTORE_NOTE), "{text:?}");
        assert_eq!(
            text.iter().filter(|t| *t == words::restore::RESTORE).count(),
            2,
            "each row has its Restore…: {text:?}"
        );

        // Left open, it reads nothing more.
        pass(&mut app, &ctx, Duration::from_millis(400));
        assert_eq!(script.count("snapshot.list"), 2);

        // The other page is the other kind's.
        app.go(Route::Wsl(WslPage::Snapshots));
        until(&mut app, &ctx, "the snapshots were listed", |app| {
            app.screens.backup.snapshots.rows.len() == 1 && !app.screens.backup.snapshots.reading()
        });
        let text = painted(&mut app, &ctx);
        assert!(says(&text, "proxyman-dev (WSL)") && !says(&text, "Proxyman stack"), "{text:?}");
        assert_eq!(script.count("snapshot.list"), 3);

        // With no service to read them, nothing is read and nothing that
        // was read is shown as if it were what is there.
        app.data.link_up = false;
        let text = painted(&mut app, &ctx);
        assert!(says(&text, say::SNAPSHOTS_NO_SERVICE), "{text:?}");
        assert!(!says(&text, "proxyman-dev (WSL)"), "{text:?}");
        pass(&mut app, &ctx, Duration::from_millis(200));
        assert_eq!(script.count("snapshot.list"), 3);
    }
    /// The daemon's line for a start made from the window carries no name,
    /// so the answer to the start is what takes the banner away.
    #[test]
    fn starting_it_from_the_window_answers_what_a_backup_left_stopped() {
        use gui::daemon::Intent;
        use superbackup_core::ipc::protocol::{ContainerActionReply, ContainerVerb};
        let script = Scripted::new();
        let (mut app, ctx) = window(script.clone());
        app.data.events.insert(0, fixtures::left_stopped_event());
        let title = say::left_stopped("pg-scratch");
        assert!(says(&painted(&mut app, &ctx), &title));

        let started = |name: &str, state: &str| {
            Reply::ContainerAction(ContainerActionReply {
                engine: MOCK_ENGINE.to_string(),
                id: "5b1c8e44a0d7".to_string(),
                name: name.to_string(),
                action: ContainerVerb::Start,
                changed: true,
                state: state.to_string(),
            })
        };
        let intent = Intent::ContainerAction("5b1c8e44a0d7".to_string(), ContainerVerb::Start);
        // Another container starting, or this one not coming up, answers
        // nothing.
        assert!(app.engines_reply(&intent, &started("shop-db-1", "running")));
        assert!(app.engines_reply(&intent, &started("pg-scratch", "exited")));
        assert!(says(&painted(&mut app, &ctx), &title));
        assert!(app.engines_reply(&intent, &started("pg-scratch", "running")));
        let text = painted(&mut app, &ctx);
        assert!(!says(&text, &title), "{text:?}");
    }

    /// A plain copy can still be ticked on the editor's Destinations page.
    /// A run of such a job is refused before it stops anything, and the
    /// page says so where the tick is.
    #[test]
    fn a_plain_copy_ticked_in_the_editor_says_what_a_run_would_do() {
        let (mut app, ctx, _script) = editing(fixtures::JOB_CONTAINERS);
        app.screens.job_editor.tab = gui::screens::job_editor::DESTINATIONS;
        let warning = say::plain_ticked("Desktop mirror");
        let said = |text: &[String]| {
            text.iter().any(|t| t.replace('\n', " ").contains("is a plain copy, and nothing"))
        };
        assert!(!said(&painted(&mut app, &ctx)), "nothing plain is ticked yet");
        app.screens
            .job_editor
            .draft
            .as_mut()
            .expect("open")
            .destination_ids
            .push(fixtures::DEST_MIRROR);
        let text = painted(&mut app, &ctx);
        assert!(said(&text), "{warning:?} is not in {text:?}");

        // A folder job with the same tick is not told that: it may.
        let (mut app, ctx, _script) = editing(fixtures::JOB_DOCS);
        app.screens.job_editor.tab = gui::screens::job_editor::DESTINATIONS;
        let draft = app.screens.job_editor.draft.as_mut().expect("open");
        if !draft.destination_ids.contains(&fixtures::DEST_MIRROR) {
            draft.destination_ids.push(fixtures::DEST_MIRROR);
        }
        assert!(!said(&painted(&mut app, &ctx)));
    }
    /// The service makes the job, so a sheet with no service to ask is
    /// blocked and says so; with the vault locked the job can still be
    /// made, and only running it is withheld.
    #[test]
    fn without_the_service_nothing_is_made_and_without_the_vault_nothing_is_run() {
        let (mut app, ctx, script) = sheet_open();
        if let Some(sheet) = &mut app.screens.backup.sheet {
            sheet.step = 1;
            sheet.destinations = vec![fixtures::DEST_LOCAL];
        }
        assert_eq!(app.backup_blocked(), None);

        app.data.link_up = false;
        assert_eq!(app.backup_blocked().as_deref(), Some(say::SERVICE_GONE));
        let text = painted(&mut app, &ctx);
        assert!(says(&text, say::SERVICE_GONE), "{text:?}");
        app.backup_create(true);
        pass(&mut app, &ctx, Duration::from_millis(200));
        assert_eq!(script.count("job.create"), 0);

        app.data.link_up = true;
        if let Some(snapshot) = &mut app.data.snapshot {
            snapshot.unlocked = false;
        }
        assert_eq!(app.backup_blocked(), None, "a locked vault does not stop a job being made");
        assert!(!app.backup_can_run());
        // (A locked window draws the lock screen and nothing else, so this
        // is asked of the sheet and not read off the screen.)
        // Asked to run as well, it makes the job and runs nothing.
        app.backup_create(true);
        until(&mut app, &ctx, "the job was made", |app| app.screens.backup.sheet.is_none());
        pass(&mut app, &ctx, Duration::from_millis(300));
        assert_eq!(script.count("job.create"), 1);
        assert_eq!(script.count("job.run"), 0);
    }

    /// The ways in that are buttons and keys of pages, not calls: a
    /// container's page, a distribution's page, and `B` on the
    /// Distributions list.
    #[test]
    fn the_pages_and_the_distributions_list_open_the_sheet_for_what_they_show() {
        // A container's page.
        let (mut app, ctx, script) = containers_open();
        let id = app
            .engines
            .containers
            .iter()
            .find(|c| c.name == "shop-db-1")
            .map(|c| c.id.clone())
            .expect("the mock's container");
        app.go(Route::Container(id));
        frame(&mut app, &ctx, WIDE);
        click(&mut app, &ctx, say::BACK_UP);
        assert_eq!(sheet(&app).kind, backup::Kind::Containers);
        assert_eq!(
            sheet(&app).containers.select,
            vec![Selector::Container("shop-db-1".to_string())]
        );
        app.backup_cancel();

        // `B` on the Distributions list, for the row under the cursor.
        app.go(Route::Wsl(WslPage::Distributions));
        until(&mut app, &ctx, "the distributions were listed", |app| app.engines.wsl.is_some());
        key(&mut app, &ctx, Key::ArrowDown, Modifiers::NONE);
        key(&mut app, &ctx, Key::B, Modifiers::NONE);
        assert_eq!(sheet(&app).kind, backup::Kind::Wsl);
        assert_eq!(sheet(&app).wsl.distro, "Ubuntu");
        app.backup_cancel();

        // A distribution's page.
        app.go(Route::Distribution("Ubuntu".to_string()));
        frame(&mut app, &ctx, WIDE);
        click(&mut app, &ctx, say::BACK_UP);
        assert_eq!(sheet(&app).kind, backup::Kind::Wsl);
        assert_eq!(sheet(&app).wsl.distro, "Ubuntu");
        assert_eq!(script.count("job.create"), 0, "opening a sheet makes nothing");
    }

    // -- restoring containers and distributions from the window -----------------

    use gui::copy_sections::restore as rsay;
    use gui::daemon::RESTORE_WAIT;
    use gui::screens::engine_restore::{self as restoring, consent_id, name_id};
    use superbackup_core::containers::restore::{
        PlanCheck, PlanChoice, PlanItem, ReplaceRow, RestoreChoice, RestoreStepRow,
    };
    use superbackup_core::containers::wsl_restore::WslRestoreChoice;
    use superbackup_core::ipc::protocol::{
        ContainerRestoreOptions, ContainerRestorePlanReply, StartedReply, WslRestoreOptions,
    };
    use superbackup_core::state::{Event as Said, Progress, RunStatus};

    /// Tall enough that nothing on a restore page is below the fold: what is
    /// scrolled out of sight is not painted, and cannot be clicked.
    const TALL: egui::Vec2 = egui::vec2(1500.0, 2600.0);

    fn tall_frame(app: &mut App, ctx: &egui::Context, events: Vec<Event>) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, TALL)),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.frame(ctx))
    }

    /// Everything a restore page paints, with where it is.
    fn tall_placed(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
        fn walk(shape: &egui::Shape, into: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(text) => into.push((
                    text.galley.text().to_string(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, into)),
                _ => {}
            }
        }
        tall_frame(app, ctx, Vec::new());
        tall_frame(app, ctx, Vec::new());
        let output = tall_frame(app, ctx, Vec::new());
        let mut out = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    fn tall_text(app: &mut App, ctx: &egui::Context) -> Vec<String> {
        tall_placed(app, ctx).into_iter().map(|(text, _)| text).collect()
    }

    /// Whether something on the page says exactly this.
    fn tall_has(app: &mut App, ctx: &egui::Context, label: &str) -> bool {
        tall_text(app, ctx).iter().any(|text| text == label)
    }

    fn tall_click(app: &mut App, ctx: &egui::Context, label: &str) {
        let at = tall_placed(app, ctx)
            .into_iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("nothing on the page says {label:?}"))
            .1
            .center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        tall_frame(app, ctx, vec![Event::PointerMoved(at)]);
        tall_frame(app, ctx, vec![button(true)]);
        tall_frame(app, ctx, vec![button(false)]);
        tall_frame(app, ctx, Vec::new());
    }

    /// Type into the field with this id, as a keyboard would.
    fn tall_type(app: &mut App, ctx: &egui::Context, field: egui::Id, text: &str) {
        ctx.memory_mut(|memory| memory.request_focus(field));
        tall_frame(app, ctx, Vec::new());
        tall_frame(app, ctx, vec![Event::Text(text.to_string())]);
        tall_frame(app, ctx, Vec::new());
    }

    /// A snapshot one of the fixture's two jobs made.
    fn stored(job: uuid::Uuid, id: &str, hours: i64, containers: &str) -> SnapshotInfo {
        let mut tags = vec![format!("tag:superbackup-job={job}")];
        if !containers.is_empty() {
            tags.push(format!("tag:superbackup-containers={containers}"));
        }
        SnapshotInfo {
            id: id.to_string(),
            destination_id: fixtures::DEST_LOCAL,
            job_id: Some(job),
            created_at: chrono::Utc::now() - chrono::Duration::hours(hours),
            source_path: "staging".into(),
            file_count: Some(12),
            total_bytes: Some(1_300_000_000),
            incomplete: false,
            tags,
        }
    }

    fn page(app: &App) -> &restoring::Open {
        app.screens.engine_restore.open.as_ref().expect("a restore page is open")
    }

    fn page_mut(app: &mut App) -> &mut restoring::Open {
        app.screens.engine_restore.open.as_mut().expect("a restore page is open")
    }

    /// The daemon's answer for exactly what the page shows is in hand.
    fn restore_planned(app: &App) -> bool {
        app.screens.engine_restore.open.as_ref().is_some_and(|open| open.planned().is_some())
    }

    /// A window with the fixture's two jobs whose stream is open, so nothing
    /// a restore says is missed.
    fn restore_window(script: &Arc<Scripted>) -> (App, egui::Context) {
        let (mut app, ctx) = window(script.clone());
        fixtures::add_container_jobs(&mut app.data);
        until(&mut app, &ctx, "the window subscribed", |_| script.handler.calls("subscribe") >= 1);
        (app, ctx)
    }

    /// The page for a snapshot of the containers job (or the distribution's),
    /// with the first plan in hand.
    fn restore_open(wsl: bool, containers: &str) -> (App, egui::Context, Arc<Scripted>) {
        let script = Scripted::new();
        let (mut app, ctx) = restore_window(&script);
        let job = if wsl { fixtures::JOB_WSL } else { fixtures::JOB_CONTAINERS };
        app.open_engine_restore(&stored(job, "k1f0c", 3, containers));
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        (app, ctx, script)
    }

    /// What every containers restore plan so far was asked about.
    fn restore_plans(script: &Scripted) -> Vec<(Option<Vec<String>>, ContainerRestoreOptions)> {
        script
            .sent("containers.restore_plan")
            .into_iter()
            .map(|request| match request {
                Request::ContainersRestorePlan { only, options, .. } => {
                    (only, *options.expect("the page always sends its options"))
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }

    fn wsl_plans(script: &Scripted) -> Vec<WslRestoreOptions> {
        script
            .sent("wsl.restore_plan")
            .into_iter()
            .map(|request| match request {
                Request::WslRestorePlan { options, .. } => {
                    *options.expect("the page always sends its options")
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }

    fn said(script: &Scripted, event: Said) {
        script.handler.publish(StreamItem::Event { event: Box::new(event) });
    }

    /// Have the daemon accept every containers restore under this run id and
    /// then say nothing: the test says what the run says.
    fn accept_restores_as(script: &Arc<Scripted>, run: uuid::Uuid) {
        script.answering(move |request| match request {
            Request::ContainersRestore { .. } => {
                Some(Ok(Reply::Started(StartedReply { run_id: run, started: true, note: None })))
            }
            _ => None,
        });
    }

    #[test]
    fn restore_on_a_snapshot_row_opens_its_page_and_asks_what_it_would_do_once() {
        let script = Scripted::new();
        script.answering(|request| match request {
            Request::SnapshotList { destination, job, .. } => {
                let destination = uuid::Uuid::parse_str(destination).expect("an id");
                let job = job.as_deref().and_then(|j| uuid::Uuid::parse_str(j).ok());
                let mut row = stored(job.expect("a job"), "k1f0c", 3, "");
                row.destination_id = destination;
                Some(Ok(Reply::Snapshots(SnapshotsReply { snapshots: vec![row] })))
            }
            _ => None,
        });
        let (mut app, ctx) = restore_window(&script);
        app.go(Route::Containers(ContainersPage::Snapshots));
        until(&mut app, &ctx, "the snapshots were listed", |app| {
            app.screens.backup.snapshots.rows.len() == 2 && !app.screens.backup.snapshots.reading()
        });
        let text = painted(&mut app, &ctx);
        assert_eq!(
            text.iter().filter(|t| *t == rsay::RESTORE).count(),
            2,
            "one Restore… for each snapshot: {text:?}"
        );
        assert_eq!(script.count("containers.restore_plan"), 0, "listing asks for no plan");

        let first = app.screens.backup.snapshots.rows[0].clone();
        click(&mut app, &ctx, rsay::RESTORE);
        assert_eq!(app.nav.current(), &Route::ContainerRestore);
        assert_eq!(page(&app).timeline.len(), 2, "the job's other snapshot is beside it");
        assert_eq!(page(&app).picked, Some(0));
        until(&mut app, &ctx, "the plan arrived", restore_planned);

        // The question names the row that was pressed, and the choices as
        // they stand: beside what is there, nothing started.
        let asked = script.sent("containers.restore_plan");
        assert_eq!(asked.len(), 1, "{asked:?}");
        let Request::ContainersRestorePlan { job, destination, snapshot, engine, only, options } =
            &asked[0]
        else {
            panic!("{asked:?}")
        };
        assert_eq!(job.as_deref(), Some(fixtures::JOB_CONTAINERS.to_string().as_str()));
        assert_eq!(destination.as_deref(), Some(first.destination_id.to_string().as_str()));
        assert_eq!(snapshot.as_deref(), Some("k1f0c"));
        assert_eq!((engine, only), (&None, &None));
        assert_eq!(options.as_deref(), Some(&ContainerRestoreOptions::default()));

        // The page is the daemon's answer: its rows, its steps, its checks.
        let text = tall_text(&mut app, &ctx);
        for expected in [
            "Proxyman stack · ",
            rsay::CREATED,
            "shop-db-1-restored",
            "a new volume, filled from the backup",
            "Create the volume shop_db-restored",
            "Port 5432 is already used by shop-db-1, so shop-db-1-restored is created but not \
             started.",
            "Nothing is started. Containers are created stopped, for you to look at first.",
            rsay::EFFECT_AS_NEW,
            rsay::GO_AS_NEW,
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        assert!(!says(&text, rsay::REMOVES), "nothing is removed, so nothing is confirmed");
        assert_eq!(app.engine_restore_blocked(), None);

        // Left alone, it asks nothing more and starts nothing.
        pass(&mut app, &ctx, Duration::from_millis(700));
        assert_eq!(script.count("containers.restore_plan"), 1);
        assert_eq!(script.count("containers.restore"), 0);

        // Another of the job's snapshots is another question.
        page_mut(&mut app).pick(Some(1));
        until(&mut app, &ctx, "the other snapshot was asked about", |_| {
            script.count("containers.restore_plan") == 2
        });
        let Request::ContainersRestorePlan { destination, .. } =
            &script.sent("containers.restore_plan")[1]
        else {
            panic!()
        };
        let second = app.screens.backup.snapshots.rows[1].destination_id.to_string();
        assert_eq!(destination.as_deref(), Some(second.as_str()));
    }

    /// An open page that nobody touches keeps neither the window nor the
    /// daemon busy.
    #[test]
    fn an_untouched_restore_page_asks_for_no_repaints_and_sends_nothing() {
        let woken = egui::Context::default();
        let script = Scripted::new();
        let mut app = App::new_with_daemon(&woken, script.clone());
        fixtures::seed(&mut app.data);
        fixtures::add_container_jobs(&mut app.data);
        app.preview_mode();
        app.engines = Engines::new();
        app.engines.set_wsl_platform(true);
        if let Some(s) = &mut app.data.snapshot {
            s.active_runs.clear();
        }
        app.toasts.clear();

        let ctx = egui::Context::default();
        ctx.set_fonts(gui::theme::fonts());
        let draw = |app: &mut App| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, WIDE)),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.frame(ctx));
            output.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or_default()
        };
        draw(&mut app);
        app.open_engine_restore(&stored(fixtures::JOB_CONTAINERS, "k1f0c", 3, ""));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !restore_planned(&app) {
            assert!(Instant::now() < deadline, "the plan never arrived");
            draw(&mut app);
            std::thread::sleep(Duration::from_millis(10));
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut so_far = script.total();
        let mut quiet_rounds = 0;
        while quiet_rounds < 3 && Instant::now() < deadline {
            let mut slept = true;
            for _ in 0..IDLE_FRAMES {
                slept &= draw(&mut app) >= Duration::from_secs(1);
            }
            std::thread::sleep(Duration::from_millis(60));
            let now = script.total();
            if now == so_far && slept {
                quiet_rounds += 1;
            } else {
                quiet_rounds = 0;
                so_far = now;
            }
        }
        assert_eq!(quiet_rounds, 3, "an open restore page kept the window awake or kept asking");
        assert_eq!(script.count("containers.restore_plan"), 1);
        assert_eq!(script.count("containers.restore"), 0);
    }

    #[test]
    fn a_changed_choice_is_asked_about_after_a_pause_and_removals_must_be_typed() {
        let (mut app, ctx, script) = restore_open(false, "");
        assert_eq!(script.count("containers.restore_plan"), 1);

        // The radio is the control: clicking it is the change.
        let changed = Instant::now();
        tall_click(&mut app, &ctx, rsay::REPLACE);
        assert_eq!(page(&app).containers.choice, RestoreChoice::Replace);
        // At once: the plan on screen was for other choices, so it is not
        // shown and not acted on, and nothing has been asked yet.
        assert!(!restore_planned(&app));
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::WAITING_FOR_PLAN));
        assert_eq!(script.count("containers.restore_plan"), 1, "a change waits out its pause");
        until(&mut app, &ctx, "the new choice was asked about", |_| {
            script.count("containers.restore_plan") == 2
        });
        assert!(
            changed.elapsed() >= Duration::from_millis(300),
            "asked {:?} after the change: the pause was not waited out",
            changed.elapsed()
        );
        assert_eq!(restore_plans(&script)[1].1.choice, RestoreChoice::Replace);
        until(&mut app, &ctx, "the plan arrived", restore_planned);

        // Exactly the daemon's rows, under the red heading.
        let text = tall_text(&mut app, &ctx);
        for expected in [
            rsay::REMOVES,
            "The container shop-db-1 is stopped and removed.",
            "The volume shop_db and everything in it is deleted.",
            rsay::CHANGED,
            rsay::GO_REPLACE,
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        assert!(says(&text, &rsay::type_to_confirm("shop-db-1")), "{text:?}");

        // Unconfirmed, the button is shut and says why; pressing it sends
        // nothing.
        let unconfirmed = rsay::unconfirmed("shop-db-1");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(unconfirmed.as_str()));
        assert!(says(&text, &unconfirmed), "the reason is on the page: {text:?}");
        tall_click(&mut app, &ctx, rsay::GO_REPLACE);
        app.engine_restore_start();
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.restore"), 0, "an unconfirmed removal was sent");

        // Something else typed is not a confirmation.
        tall_type(&mut app, &ctx, consent_id(), "shop-db");
        assert_eq!(page(&app).typed, "shop-db", "the field is the one under the red heading");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(unconfirmed.as_str()));
        tall_click(&mut app, &ctx, rsay::GO_REPLACE);
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.restore"), 0);

        // The name, typed: the button opens, and the request carries the
        // keys of the two rows that are on screen, and the choices the plan
        // was asked about.
        tall_type(&mut app, &ctx, consent_id(), "-1");
        assert_eq!(page(&app).typed, "shop-db-1");
        assert_eq!(app.engine_restore_blocked(), None);
        tall_click(&mut app, &ctx, rsay::GO_REPLACE);
        until(&mut app, &ctx, "the restore was sent", |_| script.count("containers.restore") == 1);
        let Request::ContainersRestore {
            job, destination, snapshot, only, options, replaces, ..
        } = script.sent("containers.restore").remove(0)
        else {
            panic!()
        };
        assert_eq!(
            replaces,
            Some(vec!["container:shop-db-1".to_string(), "volume:shop_db".to_string()])
        );
        assert_eq!(job.as_deref(), Some(fixtures::JOB_CONTAINERS.to_string().as_str()));
        assert_eq!(destination.as_deref(), Some(fixtures::DEST_LOCAL.to_string().as_str()));
        assert_eq!(snapshot.as_deref(), Some("k1f0c"));
        assert_eq!(only, None);
        assert_eq!(options.as_deref(), Some(&restore_plans(&script)[1].1));
        // And the daemon, which checks the keys against its own plan, took it.
        until(&mut app, &ctx, "the restore was accepted", |_| {
            script.handler.restores_asked().len() == 1
        });
        assert_eq!(
            script.handler.restores_asked()[0],
            (
                "containers.restore".to_string(),
                vec!["container:shop-db-1".to_string(), "volume:shop_db".to_string()]
            )
        );
        assert_eq!(script.count("containers.restore"), 1, "one press is one restore");
    }

    /// What was typed was typed under one list. When the list on screen is
    /// another — even one the same name would confirm — it has to be typed
    /// again, and the request names the new list.
    #[test]
    fn a_confirmation_does_not_outlive_the_list_it_was_typed_under() {
        let (mut app, ctx, script) = restore_open(false, "");
        let run = uuid::Uuid::new_v4();
        script.answering(move |request| match request {
            // With `start` on, the daemon has found one more thing to remove.
            Request::ContainersRestorePlan { options: Some(options), .. } if options.start => {
                let row = |key: &str| ReplaceRow { key: key.into(), text: format!("{key} goes.") };
                Some(Ok(Reply::ContainerRestorePlan(ContainerRestorePlanReply {
                    choice: RestoreChoice::Replace,
                    items: vec![PlanItem {
                        sign: "-".into(),
                        kind: "container".into(),
                        name: "shop-db-1".into(),
                        from: None,
                        detail: "stopped and removed".into(),
                        bytes: None,
                    }],
                    replaces: vec![
                        row("container:shop-db-1"),
                        row("volume:shop_db"),
                        row("volume:shop_cache"),
                    ],
                    ..ContainerRestorePlanReply::default()
                })))
            }
            Request::ContainersRestore { .. } => {
                Some(Ok(Reply::Started(StartedReply { run_id: run, started: true, note: None })))
            }
            _ => None,
        });
        page_mut(&mut app).containers.choice = RestoreChoice::Replace;
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        tall_type(&mut app, &ctx, consent_id(), "shop-db-1");
        assert_eq!(app.engine_restore_blocked(), None, "two rows, confirmed");

        // A choice changes. The list that was confirmed is no longer the one
        // on screen, so the confirmation is gone before the new plan is in.
        page_mut(&mut app).containers.start = true;
        frame(&mut app, &ctx, WIDE);
        assert_eq!(page(&app).typed, "", "what was typed outlived its list");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::WAITING_FOR_PLAN));
        app.engine_restore_start();
        until(&mut app, &ctx, "the plan arrived", restore_planned);

        // The new list has a third row, and the same name would confirm it.
        // It has not been typed under this list.
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, "volume:shop_cache goes."), "{text:?}");
        assert_eq!(page(&app).typed, "");
        let unconfirmed = rsay::unconfirmed("shop-db-1");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(unconfirmed.as_str()));
        tall_click(&mut app, &ctx, rsay::GO_REPLACE);
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.restore"), 0, "rows nobody confirmed were sent");

        tall_type(&mut app, &ctx, consent_id(), "shop-db-1");
        tall_click(&mut app, &ctx, rsay::GO_REPLACE);
        until(&mut app, &ctx, "the restore was sent", |_| script.count("containers.restore") == 1);
        let Request::ContainersRestore { replaces, options, .. } =
            script.sent("containers.restore").remove(0)
        else {
            panic!()
        };
        assert_eq!(
            replaces,
            Some(vec![
                "container:shop-db-1".to_string(),
                "volume:shop_db".to_string(),
                "volume:shop_cache".to_string()
            ]),
            "the keys of the list on screen, and of no older one"
        );
        assert!(options.expect("options").start);
    }

    /// A volume a restore deletes is copied to a file first unless the box
    /// is unticked, and the page says where before the name is typed.
    #[test]
    fn a_replace_keeps_a_copy_of_each_volume_unless_it_is_unticked() {
        let (mut app, ctx, script) = restore_open(false, "");
        // Beside what is there nothing is deleted: no box, and the default.
        let text = tall_text(&mut app, &ctx);
        assert!(!says(&text, rsay::VOLUME_COPY), "{text:?}");
        let (_, options) = restore_plans(&script).pop().expect("asked");
        assert!(options.safety_copy);

        page_mut(&mut app).containers.choice = RestoreChoice::Replace;
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let (_, options) = restore_plans(&script).pop().expect("asked");
        assert!(options.safety_copy, "kept unless it is unticked");
        let folder = "/var/lib/superbackup/volumes-replaced";
        let on_the_card = rsay::volume_copies(folder);
        let text = tall_text(&mut app, &ctx);
        for expected in [rsay::VOLUME_COPY, rsay::VOLUME_COPY_NOTE, on_the_card.as_str()] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        assert!(on_the_card.contains("not encrypted") && on_the_card.contains("never deletes"));

        // Unticked, the plan is asked for again without it, and the card
        // promises no copy.
        page_mut(&mut app).containers.safety_copy = false;
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let (_, options) = restore_plans(&script).pop().expect("asked");
        assert!(!options.safety_copy);
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, rsay::VOLUME_COPY_OFF), "{text:?}");
        assert!(!says(&text, &on_the_card) && !says(&text, rsay::VOLUME_COPY_NOTE), "{text:?}");

        // Ticked again and run: the request carries it, and the result
        // names the file each volume is in.
        page_mut(&mut app).containers.safety_copy = true;
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        tall_type(&mut app, &ctx, consent_id(), "shop-db-1");
        tall_click(&mut app, &ctx, rsay::GO_REPLACE);
        until(&mut app, &ctx, "it ended", |app| {
            page(app).run.as_ref().is_some_and(|run| !run.live())
        });
        let Request::ContainersRestore { options, .. } =
            script.sent("containers.restore").remove(0)
        else {
            panic!()
        };
        assert!(options.expect("options").safety_copy);
        let file = format!("{folder}/shop_db-before-restore-20261201-020007.tar");
        let text = tall_text(&mut app, &ctx);
        for expected in [rsay::VOLUMES_KEPT, rsay::volume_kept("shop_db", &file).as_str()] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
    }

    #[test]
    fn a_refusal_shuts_the_button_and_is_said_in_the_daemons_words() {
        let (mut app, ctx, script) = restore_open(false, "");
        {
            let form = &mut page_mut(&mut app).containers;
            form.choice = RestoreChoice::VolumesOnly;
            form.replace_volumes = true;
        }
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let (only, options) = restore_plans(&script).pop().expect("a plan was asked for");
        assert_eq!(only, None);
        assert!(options.replace_volumes && options.choice == RestoreChoice::VolumesOnly);

        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, rsay::REFUSED), "{text:?}");
        assert!(
            says(
                &text,
                "Nothing was changed. The volume shop_db is in use by the container shop-db-1, \
                 which this restore does not replace."
            ),
            "the daemon's own sentence: {text:?}"
        );
        assert!(says(&text, rsay::REFUSED_SHORT), "the bar says why it is shut: {text:?}");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::REFUSED_SHORT));
        tall_click(&mut app, &ctx, rsay::GO_VOLUMES_OVER);
        app.engine_restore_start();
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("containers.restore"), 0, "a refused restore was sent");

        // The way out the daemon names is a button that sets that option.
        tall_click(&mut app, &ctx, "Replace shop-db-1 and its volumes");
        assert_eq!(page(&app).containers.choice, RestoreChoice::Replace);
    }

    #[test]
    fn a_way_past_a_check_sets_its_option_and_a_check_nobody_knows_is_still_drawn() {
        let (mut app, ctx, script) = restore_open(false, "");

        // Two ways past the taken port. One names a control that would
        // change nothing — nothing is started as it is — so it is words.
        assert!(tall_has(&mut app, &ctx, "Create it and leave it stopped"));
        tall_click(&mut app, &ctx, "Create it and leave it stopped");
        assert!(!page(&app).containers.start);
        pass(&mut app, &ctx, Duration::from_millis(600));
        assert_eq!(script.count("containers.restore_plan"), 1, "words are not a button");

        // The other opens a row of the port editor, with the cursor in it.
        tall_click(&mut app, &ctx, "Publish it on another port");
        assert_eq!(page(&app).containers.ports.len(), 1);
        tall_frame(&mut app, &ctx, Vec::new());
        tall_frame(&mut app, &ctx, vec![Event::Text("5432".into())]);
        assert_eq!(page(&app).containers.ports[0].0, "5432", "the cursor is in the new row");
        // Half a row is not a choice yet: nothing is asked.
        pass(&mut app, &ctx, Duration::from_millis(600));
        assert_eq!(script.count("containers.restore_plan"), 1);
        page_mut(&mut app).containers.ports[0].1 = "5433".into();
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let (_, options) = restore_plans(&script).pop().expect("asked");
        assert_eq!(options.ports.get(&5432), Some(&5433));
        assert!(tall_has(&mut app, &ctx, "Port 5432 is published as 5433 instead."));

        // A plan from a newer daemon: a check, a level, a step and a way out
        // this window has never heard of. All of it is drawn; the way out
        // that names no control here is words, and changes nothing.
        script.answering(|request| match request {
            Request::ContainersRestorePlan { options: Some(options), .. } if options.pull => {
                Some(Ok(Reply::ContainerRestorePlan(ContainerRestorePlanReply {
                    choice: RestoreChoice::AsNew,
                    steps: vec![RestoreStepRow {
                        kind: "safety_copy".into(),
                        target: "shop_db".into(),
                        text: "Keep a copy of shop_db first".into(),
                    }],
                    checks: vec![
                        PlanCheck {
                            code: "privilege".into(),
                            level: "warning".into(),
                            target: String::new(),
                            text: "Docker runs as another user than the service.".into(),
                            choices: vec![
                                PlanChoice {
                                    option: "safety_copy=true".into(),
                                    text: "Keep a copy first".into(),
                                },
                                PlanChoice {
                                    option: "choice=replace".into(),
                                    text: "Replace what is there instead".into(),
                                },
                            ],
                        },
                        PlanCheck {
                            code: "moon".into(),
                            level: "curious".into(),
                            target: String::new(),
                            text: "The moon is full.".into(),
                            choices: Vec::new(),
                        },
                    ],
                    ..ContainerRestorePlanReply::default()
                })))
            }
            _ => None,
        });
        page_mut(&mut app).containers.pull = true;
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let text = tall_text(&mut app, &ctx);
        for expected in [
            "Keep a copy of shop_db first",
            "Docker runs as another user than the service.",
            "Keep a copy first",
            "The moon is full.",
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        let asked = script.count("containers.restore_plan");
        let before = page(&app).containers.clone();
        tall_click(&mut app, &ctx, "Keep a copy first");
        assert_eq!(page(&app).containers, before, "a way out with no control here did something");
        tall_click(&mut app, &ctx, "Replace what is there instead");
        assert_eq!(page(&app).containers.choice, RestoreChoice::Replace);
        assert_eq!(script.count("containers.restore_plan"), asked, "and that waits out its pause");
    }

    #[test]
    fn the_containers_of_a_snapshot_can_be_left_out_and_none_is_not_all() {
        let (mut app, ctx, script) = restore_open(false, "shop-db-1,scratch");
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, rsay::ONLY) && says(&text, "scratch"), "{text:?}");
        assert_eq!(restore_plans(&script)[0].0, None, "every container is no list");

        // Through the tick box itself.
        tall_click(&mut app, &ctx, "scratch");
        assert_eq!(page(&app).containers.only(), Some(vec!["shop-db-1".to_string()]));
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        assert_eq!(restore_plans(&script)[1].0, Some(vec!["shop-db-1".to_string()]));

        // None ticked: nothing is asked — an empty list would mean all of
        // them — and the button says what is missing.
        tall_click(&mut app, &ctx, "shop-db-1");
        assert_eq!(page(&app).containers.only(), Some(Vec::new()));
        pass(&mut app, &ctx, Duration::from_millis(600));
        assert_eq!(script.count("containers.restore_plan"), 2);
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::NEEDS_CONTAINER));
        app.engine_restore_start();
        pass(&mut app, &ctx, Duration::from_millis(100));
        assert_eq!(script.count("containers.restore"), 0);

        // A container the daemon does not find in the backup: its words.
        page_mut(&mut app).containers.held[1].1 = true;
        until(&mut app, &ctx, "the daemon answered", |_| {
            script.count("containers.restore_plan") == 3
        });
        until(&mut app, &ctx, "the refusal arrived", |app| {
            matches!(
                page(app).plan.view(Some(&page(app).subject())),
                restoring::PlanView::Failed(_)
            )
        });
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, "This backup holds no container called \"scratch\""), "{text:?}");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::NO_PLAN));
    }

    #[test]
    fn extracting_needs_a_folder_before_anything_is_asked() {
        let (mut app, ctx, script) = restore_open(false, "");
        page_mut(&mut app).containers.choice = RestoreChoice::Extract;
        pass(&mut app, &ctx, Duration::from_millis(600));
        assert_eq!(script.count("containers.restore_plan"), 1, "no folder, no question");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::NEEDS_FOLDER));
        assert!(tall_has(&mut app, &ctx, rsay::PLAN_NEEDS_FOLDER));

        let folder = if cfg!(windows) { r"D:\restored\shop" } else { "/tmp/restored/shop" };
        page_mut(&mut app).containers.target = folder.to_string();
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let (_, options) = restore_plans(&script).pop().expect("asked");
        assert_eq!(options.choice, RestoreChoice::Extract);
        assert_eq!(options.target.as_deref(), Some(std::path::Path::new(folder)));
        assert!(!options.start && options.ports.is_empty(), "nothing that goes with an engine");
        let Request::ContainersRestorePlan { engine, .. } =
            script.sent("containers.restore_plan").pop().expect("asked")
        else {
            panic!()
        };
        assert_eq!(engine, None);

        tall_click(&mut app, &ctx, rsay::GO_EXTRACT);
        until(&mut app, &ctx, "it finished", |app| {
            page(app).run.as_ref().is_some_and(|run| !run.live())
        });
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, rsay::DONE), "{text:?}");
        assert!(says(&text, &rsay::written_to(folder)), "{text:?}");
        assert!(says(&text, "volumes/shop_db-4e5f6a7b"), "{text:?}");
        assert!(says(&text, &rsay::skipped(3)), "what was not written is said: {text:?}");
    }

    #[test]
    fn a_run_is_followed_by_what_the_daemon_says_and_stop_names_it() {
        let (mut app, ctx, script) = restore_open(false, "");
        let run = uuid::Uuid::new_v4();
        accept_restores_as(&script, run);
        tall_click(&mut app, &ctx, rsay::GO_AS_NEW);
        until(&mut app, &ctx, "the run opened", |app| page(app).run.is_some());
        assert_eq!(page(&app).run.as_ref().map(|run| run.run_id), Some(run));
        assert_eq!(app.nav.current(), &Route::ContainerRestore);
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, &rsay::running("Proxyman stack")), "{text:?}");
        assert!(says(&text, &rsay::step(rsay::PHASE_STARTING)), "{text:?}");
        assert!(!says(&text, rsay::GO_AS_NEW), "the choices are not offered over a run: {text:?}");

        // Another run's lines are not this one's.
        said(
            &script,
            Said::info("restore.phase", "Restoring something else: Importing.")
                .with_run(uuid::Uuid::new_v4())
                .with_field("phase", "import"),
        );
        said(
            &script,
            Said::info("restore.phase", "Restoring the mock backup: Unpacking into shop_db.")
                .with_run(run)
                .with_field("phase", "volumes"),
        );
        script.handler.publish(StreamItem::Progress {
            run_id: run,
            job_id: run,
            destination_id: uuid::Uuid::nil(),
            status: RunStatus::Running,
            progress: Box::new(Progress {
                bytes_processed: 12 * 1024 * 1024,
                bytes_total: Some(48 * 1024 * 1024),
                current_path: Some("Copying volume shop_db-restored".into()),
                ..Progress::default()
            }),
        });
        until(&mut app, &ctx, "the bytes arrived", |app| {
            page(app).run.as_ref().is_some_and(|run| run.progress.is_some())
        });
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, &rsay::step(rsay::PHASE_VOLUMES)), "{text:?}");
        assert!(says(&text, "Copying volume shop_db-restored"), "{text:?}");
        let copied = rsay::copied(
            &gui::format::bytes(12 * 1024 * 1024),
            &gui::format::bytes(48 * 1024 * 1024),
        );
        assert!(says(&text, &copied), "{text:?}");
        assert!(!says(&text, "Restoring something else"), "{text:?}");

        // A step this window has no words for is shown in the daemon's.
        said(
            &script,
            Said::info("restore.phase", "Restoring the mock backup: Defragmenting the moon.")
                .with_run(run)
                .with_field("phase", "defragment"),
        );
        until(&mut app, &ctx, "the step arrived", |app| {
            page(app).run.as_ref().and_then(|run| run.phase()).is_some_and(|p| p.0 == "defragment")
        });
        script.handler.publish(StreamItem::Progress {
            run_id: run,
            job_id: run,
            destination_id: uuid::Uuid::nil(),
            status: RunStatus::Running,
            progress: Box::new(Progress::default()),
        });
        until(&mut app, &ctx, "the count ended", |app| {
            page(app)
                .run
                .as_ref()
                .and_then(|run| run.progress.as_ref())
                .is_some_and(|p| p.current_path.is_none())
        });
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, "Defragmenting the moon"), "{text:?}");

        // Stop asks the daemon to stop this run, by its id, once.
        tall_click(&mut app, &ctx, rsay::STOP);
        until(&mut app, &ctx, "the stop was sent", |_| script.count("job.stop") == 1);
        match script.sent("job.stop").remove(0) {
            Request::JobStop { run_id } => assert_eq!(run_id, run),
            other => panic!("{other:?}"),
        }
        assert!(tall_has(&mut app, &ctx, rsay::STOPPING));
        app.engine_restore_stop();
        pass(&mut app, &ctx, Duration::from_millis(100));
        assert_eq!(script.count("job.stop"), 1, "asked once");

        // It ends as stopped, having removed something it did not put back:
        // what is left is listed as the daemon listed it.
        let left = serde_json::json!({
            "made": [{ "kind": "volume", "name": "shop_db-restored", "id": null, "from": "shop_db" }],
            "removed": [{ "kind": "container", "name": "shop-db-1", "id": null, "from": null }],
            "undone": false,
        });
        said(
            &script,
            Said::error("restore.failed", "The restore was stopped. It left a volume behind.")
                .with_run(run)
                .with_field("cancelled", true)
                .with_field("left", left),
        );
        until(&mut app, &ctx, "it ended", |app| {
            page(app).run.as_ref().is_some_and(|run| !run.live())
        });
        let text = tall_text(&mut app, &ctx);
        for expected in [
            rsay::STOPPED,
            "The restore was stopped. It left a volume behind.",
            rsay::LEFT_MADE,
            rsay::thing_from("Volume", "shop_db-restored", "shop_db").as_str(),
            rsay::LEFT_REMOVED,
            rsay::thing("Container", "shop-db-1").as_str(),
            rsay::NOT_UNDONE,
            rsay::AGAIN,
            rsay::CLOSE,
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        assert!(!says(&text, rsay::STOP) || !tall_has(&mut app, &ctx, rsay::STOP), "{text:?}");

        // Running it again is the choices again, with a plan made for how
        // things are now.
        let asked = script.count("containers.restore_plan");
        tall_click(&mut app, &ctx, rsay::AGAIN);
        assert!(page(&app).run.is_none());
        until(&mut app, &ctx, "a new plan was asked for", |_| {
            script.count("containers.restore_plan") == asked + 1
        });
        assert_eq!(script.count("containers.restore"), 1, "nothing is run again by itself");
    }

    #[test]
    fn a_finished_restore_says_what_was_made_started_and_left_stopped() {
        let (mut app, ctx, script) = restore_open(false, "");
        let run = uuid::Uuid::new_v4();
        accept_restores_as(&script, run);
        tall_click(&mut app, &ctx, rsay::GO_AS_NEW);
        until(&mut app, &ctx, "the run opened", |app| page(app).run.is_some());

        let result = serde_json::json!({
            "made": [
                { "kind": "volume", "name": "shop_db-restored", "id": null, "from": "shop_db" },
                { "kind": "container", "name": "shop-db-1-restored", "id": "3333", "from": "shop-db-1" },
                { "kind": "container", "name": "shop-web-1", "id": "4444", "from": "shop-web-1" },
            ],
            "images": ["postgres:16"],
            "removed": [{ "kind": "container", "name": "old-web", "id": null, "from": null }],
            "started": ["shop-web-1"],
            "not_started": [{ "name": "shop-db-1-restored", "reason": "a port it publishes is in use" }],
            "warnings": ["The volume shop_db was copied while in use."],
            "notes": ["shop-db-1 had written 2.0 MB outside its volumes."],
        });
        said(
            &script,
            Said::warn("restore.warning", "The volume shop_db was copied while in use.")
                .with_run(run),
        );
        let sentence = "The restore of the mock backup onto Docker Desktop made 2 containers.";
        said(
            &script,
            Said::info("containers.restored", sentence).with_run(run).with_field("result", result),
        );
        // Not over until the daemon says it is.
        until(&mut app, &ctx, "the result arrived", |app| {
            page(app).run.as_ref().is_some_and(|run| run.restored().is_some())
        });
        assert!(page(&app).run.as_ref().is_some_and(|run| run.live()));
        said(&script, Said::info("restore.finished", sentence).with_run(run));
        until(&mut app, &ctx, "it finished", |app| {
            page(app).run.as_ref().is_some_and(|run| !run.live())
        });

        let text = tall_text(&mut app, &ctx);
        for expected in [
            rsay::DONE,
            sentence,
            rsay::MADE,
            rsay::thing_from("Volume", "shop_db-restored", "shop_db").as_str(),
            rsay::thing_from("Container", "shop-db-1-restored", "shop-db-1").as_str(),
            // Made under the name it had: said once.
            rsay::thing("Container", "shop-web-1").as_str(),
            rsay::IMAGES,
            "postgres:16",
            rsay::REMOVED,
            rsay::thing("Container", "old-web").as_str(),
            rsay::STARTED,
            rsay::NOT_STARTED,
            rsay::not_started_row("shop-db-1-restored", "a port it publishes is in use").as_str(),
            rsay::WARNINGS,
            "The volume shop_db was copied while in use.",
            rsay::NOTES,
            "shop-db-1 had written 2.0 MB outside its volumes.",
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        assert_eq!(
            text.iter().filter(|t| t.as_str() == sentence).count(),
            2,
            "in the headline and once in what it said, not once per event: {text:?}"
        );
        assert!(!says(&text, rsay::AGAIN), "nothing to run again: {text:?}");
        assert_eq!(script.count("job.stop"), 0);

        tall_click(&mut app, &ctx, rsay::CLOSE);
        assert!(app.screens.engine_restore.open.is_none());
        assert_eq!(app.nav.current(), &Route::Containers(ContainersPage::Snapshots));
    }

    #[test]
    fn a_restore_that_breaks_shows_what_it_left_and_can_be_looked_at_again() {
        let (mut app, ctx, script) = restore_open(false, "");
        script.handler.fail_restores(true);
        tall_click(&mut app, &ctx, rsay::GO_AS_NEW);
        until(&mut app, &ctx, "it ended", |app| {
            page(app).run.as_ref().is_some_and(|run| !run.live())
        });
        let text = tall_text(&mut app, &ctx);
        for expected in [
            rsay::FAILED,
            "The engine stopped answering while the volume was being filled.",
            rsay::LEFT_MADE,
            rsay::thing_from("Volume", "shop_db-restored", "shop_db").as_str(),
            rsay::NOT_UNDONE,
            // The line the daemon wrote about it, in what it said.
            "It made the volume shop_db-restored, which is still there.",
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        assert!(!says(&text, rsay::DONE) && !says(&text, rsay::LEFT_REMOVED), "{text:?}");

        // Ended while another page was in front, it is said there.
        script.handler.fail_restores(false);
        tall_click(&mut app, &ctx, rsay::AGAIN);
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        app.toasts.clear();
        tall_click(&mut app, &ctx, rsay::GO_AS_NEW);
        app.go(Route::Dashboard);
        until(&mut app, &ctx, "it finished", |app| {
            page(app).run.as_ref().is_some_and(|run| !run.live())
        });
        let text = painted(&mut app, &ctx);
        assert!(says(&text, &rsay::finished_toast("Proxyman stack")), "{text:?}");
        // And a Restore… pressed now goes to nothing stale.
        app.open_engine_restore(&stored(fixtures::JOB_CONTAINERS, "k2", 5, ""));
        assert!(page(&app).run.is_none(), "a finished run is not kept over a new page");
    }

    /// These requests are confirmed with the passphrase when the daemon asks
    /// for it, as removing a destination is, and the answer to the request
    /// that is sent again is still the page's.
    #[test]
    fn the_passphrase_is_asked_for_and_the_restore_goes_on_from_there() {
        let (mut app, ctx, script) = restore_open(false, "");
        let refused = Arc::new(AtomicBool::new(false));
        let once = refused.clone();
        script.answering(move |request| match request {
            Request::ContainersRestore { .. } if !once.swap(true, Ordering::SeqCst) => {
                Some(Err(Error::NeedsConfirmation))
            }
            _ => None,
        });
        tall_click(&mut app, &ctx, rsay::GO_AS_NEW);
        until(&mut app, &ctx, "the passphrase was asked for", |app| app.modal_is_unlock());
        assert!(page(&app).confirming && !page(&app).sending);
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::CONFIRMING));
        assert!(page(&app).run.is_none());
        assert_eq!(script.count("containers.restore"), 1);

        app.unlock("correct horse".to_string());
        until(&mut app, &ctx, "the restore was sent again", |_| {
            script.count("containers.restore") == 2
        });
        let sent = script.sent("containers.restore");
        assert_eq!(
            serde_json::to_string(&sent[0]).expect("json"),
            serde_json::to_string(&sent[1]).expect("json"),
            "the same request, not a new one"
        );
        until(&mut app, &ctx, "the run opened", |app| page(app).run.is_some());
        assert!(!page(&app).confirming && !page(&app).sending);
        until(&mut app, &ctx, "it finished", |app| {
            page(app).run.as_ref().is_some_and(|run| !run.live())
        });
        assert!(tall_has(&mut app, &ctx, rsay::DONE));

        // Walking away from the prompt starts nothing, and the page is the
        // choices again.
        let (mut app, ctx, script) = restore_open(false, "");
        script.answering(|request| match request {
            Request::ContainersRestore { .. } => Some(Err(Error::NeedsConfirmation)),
            _ => None,
        });
        tall_click(&mut app, &ctx, rsay::GO_AS_NEW);
        until(&mut app, &ctx, "the passphrase was asked for", |app| app.modal_is_unlock());
        app.forget_blocked();
        app.modal = None;
        frame(&mut app, &ctx, WIDE);
        assert!(!page(&app).confirming);
        assert_eq!(app.engine_restore_blocked(), None);
        assert_eq!(script.count("containers.restore"), 1);
    }

    #[test]
    fn a_restore_the_daemon_will_not_start_is_said_on_the_page_and_planned_again() {
        let (mut app, ctx, script) = restore_open(false, "");
        script.answering(|request| match request {
            Request::ContainersRestore { .. } => Some(Err(Error::Validation(
                "Nothing was changed. The engine is not the one the plan was made for.".into(),
            ))),
            _ => None,
        });
        let asked = script.count("containers.restore_plan");
        tall_click(&mut app, &ctx, rsay::GO_AS_NEW);
        until(&mut app, &ctx, "the refusal arrived", |app| page(app).error.is_some());
        assert!(!page(&app).sending && page(&app).run.is_none());
        let text = tall_text(&mut app, &ctx);
        let reason = rsay::not_started(
            "Nothing was changed. The engine is not the one the plan was made for.",
        );
        assert!(says(&text, &reason), "{text:?}");
        // What the daemon found is not what the page showed: it asks again.
        until(&mut app, &ctx, "the plan was asked for again", |_| {
            script.count("containers.restore_plan") == asked + 1
        });
    }

    #[test]
    fn with_no_service_or_a_locked_vault_nothing_is_asked_and_the_button_says_why() {
        let (mut app, ctx, script) = restore_open(false, "");
        // Any answer is a sign of life, so everything that is still on its
        // way is let in before the service is taken to be gone.
        pass(&mut app, &ctx, Duration::from_millis(500));
        let asked = script.total();

        app.data.link_up = false;
        page_mut(&mut app).containers.choice = RestoreChoice::Replace;
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, rsay::NO_SERVICE) && says(&text, rsay::SERVICE_GONE), "{text:?}");
        assert!(!says(&text, "shop-db-1-restored"), "an old plan is not what is there: {text:?}");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::SERVICE_GONE));
        tall_click(&mut app, &ctx, rsay::GO_REPLACE);
        app.engine_restore_start();
        pass(&mut app, &ctx, Duration::from_millis(600));
        let all: Vec<String> = script
            .asked
            .lock()
            .expect("the record")
            .iter()
            .map(|request| request.command().to_string())
            .collect();
        assert_eq!(script.total(), asked, "sent to a service that is not there: {all:?}");

        // A locked vault: the window shows its lock screen, and the page
        // behind it neither asks nor starts.
        app.data.link_up = true;
        if let Some(snapshot) = &mut app.data.snapshot {
            snapshot.unlocked = false;
        }
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::LOCKED_SHORT));
        app.engine_restore_start();
        pass(&mut app, &ctx, Duration::from_millis(600));
        assert_eq!(script.total(), asked);

        // Unlocked again, the changed choice is asked about.
        if let Some(snapshot) = &mut app.data.snapshot {
            snapshot.unlocked = true;
        }
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        assert_eq!(restore_plans(&script).pop().expect("asked").1.choice, RestoreChoice::Replace);
    }

    #[test]
    fn a_distribution_is_restored_under_the_name_the_plan_gives_or_in_place_of_one() {
        let (mut app, ctx, script) = restore_open(true, "");
        assert_eq!(app.nav.current(), &Route::WslRestore);
        assert_eq!(script.count("containers.restore_plan"), 0);
        let asked = script.sent("wsl.restore_plan");
        let Request::WslRestorePlan { job, destination, snapshot, distro, options } = &asked[0]
        else {
            panic!("{asked:?}")
        };
        assert_eq!(job.as_deref(), Some(fixtures::JOB_WSL.to_string().as_str()));
        assert_eq!(destination.as_deref(), Some(fixtures::DEST_LOCAL.to_string().as_str()));
        assert_eq!((snapshot.as_deref(), distro), (Some("k1f0c"), &None));
        assert_eq!(options.as_deref(), Some(&WslRestoreOptions::default()));

        // The name is the plan's: the window proposes none of its own.
        let text = tall_text(&mut app, &ctx);
        for expected in [
            "proxyman-dev (WSL) · ",
            rsay::name_default("Ubuntu-restored").as_str(),
            rsay::wsl_as("Ubuntu-restored").as_str(),
            "Import it as Ubuntu-restored, with its disk in /var/lib/superbackup/wsl/Ubuntu-restored",
            "No distribution is called Ubuntu-restored.",
            rsay::GO_WSL_AS_NEW,
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        assert_eq!(app.engine_restore_blocked(), None);

        // A name that is taken: typed as it is, sent as it is, and refused
        // by the plan, not by the window.
        tall_type(&mut app, &ctx, name_id(), "Ubuntu");
        assert_eq!(page(&app).distro.name, "Ubuntu");
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        assert_eq!(wsl_plans(&script).pop().expect("asked").name.as_deref(), Some("Ubuntu"));
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, rsay::REFUSED), "{text:?}");
        assert!(
            says(&text, "A distribution called Ubuntu is already registered. It is not touched."),
            "{text:?}"
        );
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::REFUSED_SHORT));
        tall_click(&mut app, &ctx, rsay::GO_WSL_AS_NEW);
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("wsl.restore"), 0);

        // Its two ways out are both controls here.
        ctx.memory_mut(|memory| memory.surrender_focus(name_id()));
        tall_frame(&mut app, &ctx, Vec::new());
        tall_click(&mut app, &ctx, "Import it under another name");
        assert!(ctx.memory(|memory| memory.has_focus(name_id())), "the cursor is in the name");
        tall_click(&mut app, &ctx, "Replace Ubuntu");
        assert_eq!(page(&app).distro.choice, WslRestoreChoice::Replace);
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let options = wsl_plans(&script).pop().expect("asked");
        assert_eq!(options.choice, WslRestoreChoice::Replace);
        assert!(options.safety_copy, "kept unless it is unticked");

        // Replacing: the row, where the copy of what is there goes, and what
        // that copy is.
        let safety = "/var/lib/superbackup/wsl-replaced/Ubuntu-before-restore.tar";
        let text = tall_text(&mut app, &ctx);
        for expected in [
            rsay::REMOVES,
            "The distribution Ubuntu is unregistered and its disk deleted.",
            rsay::safety_copy(safety).as_str(),
            rsay::type_to_confirm("Ubuntu").as_str(),
            "The existing distribution Ubuntu is unregistered, which deletes its disk",
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        assert!(rsay::safety_copy(safety).contains("not encrypted"));
        assert!(rsay::safety_copy(safety).contains("never deletes"));
        let unconfirmed = rsay::unconfirmed("Ubuntu");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(unconfirmed.as_str()));
        tall_click(&mut app, &ctx, rsay::GO_WSL_REPLACE);
        pass(&mut app, &ctx, Duration::from_millis(150));
        assert_eq!(script.count("wsl.restore"), 0, "an unconfirmed replacement was sent");

        tall_type(&mut app, &ctx, consent_id(), "Ubuntu");
        assert_eq!(app.engine_restore_blocked(), None);
        tall_click(&mut app, &ctx, rsay::GO_WSL_REPLACE);
        until(&mut app, &ctx, "the restore was sent", |_| script.count("wsl.restore") == 1);
        let Request::WslRestore { replaces, options, snapshot, .. } =
            script.sent("wsl.restore").remove(0)
        else {
            panic!()
        };
        assert_eq!(replaces, Some(vec!["distro:Ubuntu".to_string()]));
        assert_eq!(snapshot.as_deref(), Some("k1f0c"));
        let options = options.expect("options");
        assert_eq!(options.choice, WslRestoreChoice::Replace);
        assert_eq!(options.name.as_deref(), Some("Ubuntu"));
        assert_eq!(
            script.handler.restores_asked(),
            vec![("wsl.restore".to_string(), vec!["distro:Ubuntu".to_string()])]
        );

        until(&mut app, &ctx, "it finished", |app| {
            page(app).run.as_ref().is_some_and(|run| !run.live())
        });
        let text = tall_text(&mut app, &ctx);
        for expected in [
            rsay::DONE,
            "The mock imported the distribution.",
            rsay::wsl_as("Ubuntu").as_str(),
            rsay::REPLACED,
            rsay::safety_kept(safety).as_str(),
            rsay::wsl_opens_as("ada").as_str(),
        ] {
            assert!(says(&text, expected), "{expected:?} is not on the page: {text:?}");
        }
        tall_click(&mut app, &ctx, rsay::CLOSE);
        assert_eq!(app.nav.current(), &Route::Wsl(WslPage::Snapshots));
    }

    #[test]
    fn a_distributions_choices_are_sent_only_where_they_are_on_screen() {
        let (mut app, ctx, script) = restore_open(true, "");

        // Without the safety copy: the daemon's warning, and no path.
        {
            let form = &mut page_mut(&mut app).distro;
            form.choice = WslRestoreChoice::Replace;
            form.safety_copy = false;
            form.default_user = false;
            form.start = true;
        }
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let options = wsl_plans(&script).pop().expect("asked");
        assert!(!options.safety_copy && !options.default_user && options.start);
        assert_eq!(options.name, None, "an empty name is the daemon's to choose");
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, rsay::SAFETY_COPY_OFF), "{text:?}");
        assert!(!says(&text, "wsl-replaced"), "no copy is promised: {text:?}");
        assert!(says(&text, "Start Ubuntu once"), "{text:?}");

        // Saving the export: a file first, and none of what goes with an
        // import.
        page_mut(&mut app).distro.choice = WslRestoreChoice::SaveExport;
        let asked = script.count("wsl.restore_plan");
        pass(&mut app, &ctx, Duration::from_millis(600));
        assert_eq!(script.count("wsl.restore_plan"), asked, "no file, no question");
        assert_eq!(app.engine_restore_blocked().as_deref(), Some(rsay::NEEDS_FILE));
        let file = if cfg!(windows) { r"D:\exports\ubuntu.tar" } else { "/tmp/exports/ubuntu.tar" };
        page_mut(&mut app).distro.target = file.to_string();
        until(&mut app, &ctx, "the plan arrived", restore_planned);
        let options = wsl_plans(&script).pop().expect("asked");
        assert_eq!(options.choice, WslRestoreChoice::SaveExport);
        assert_eq!(options.target.as_deref(), Some(std::path::Path::new(file)));
        assert!(!options.start && options.name.is_none() && options.location.is_none());
        let text = tall_text(&mut app, &ctx);
        assert!(says(&text, &rsay::wsl_file(file)), "{text:?}");
        assert!(!says(&text, rsay::REMOVES), "{text:?}");
        assert_eq!(app.engine_restore_blocked(), None);
    }

    #[test]
    fn a_restore_page_with_nothing_open_says_so_and_asks_nothing() {
        let script = Scripted::new();
        let (mut app, ctx) = restore_window(&script);
        let before = script.total();
        for (route, back) in [
            (Route::ContainerRestore, Route::Containers(ContainersPage::Snapshots)),
            (Route::WslRestore, Route::Wsl(WslPage::Snapshots)),
        ] {
            app.go(route);
            let text = painted(&mut app, &ctx);
            assert!(says(&text, rsay::NOTHING_OPEN), "{text:?}");
            click(&mut app, &ctx, rsay::TO_SNAPSHOTS);
            assert_eq!(app.nav.current(), &back);
        }
        // A containers restore is not a distribution's page.
        app.open_engine_restore(&stored(fixtures::JOB_CONTAINERS, "k1f0c", 3, ""));
        app.go(Route::WslRestore);
        let text = painted(&mut app, &ctx);
        assert!(says(&text, rsay::NOTHING_OPEN), "{text:?}");
        pass(&mut app, &ctx, Duration::from_millis(300));
        assert_eq!(script.count("wsl.restore_plan"), 0);
        assert_eq!(script.count("containers.restore_plan"), 0, "a page not in front asks nothing");
        let _ = before;

        // A snapshot whose job is gone cannot be restored from here.
        app.screens.engine_restore.open = None;
        app.toasts.clear();
        app.open_engine_restore(&stored(uuid::Uuid::new_v4(), "k9", 3, ""));
        assert!(app.screens.engine_restore.open.is_none());
        let text = painted(&mut app, &ctx);
        assert!(says(&text, rsay::NO_JOB), "{text:?}");
    }

    /// A restore plan reads the backup's description out of its repository
    /// before it can answer. The command line waits three minutes for that;
    /// so does the window.
    #[test]
    fn a_restore_plan_and_a_restore_are_waited_for_as_long_as_the_command_line_waits() {
        let usual = Duration::from_secs(30);
        assert!(RESTORE_WAIT >= Duration::from_secs(180));
        let requests = [
            Request::ContainersRestorePlan {
                job: None,
                destination: None,
                snapshot: None,
                engine: None,
                only: None,
                options: None,
            },
            Request::ContainersRestore {
                job: None,
                destination: None,
                snapshot: None,
                engine: None,
                only: None,
                options: None,
                replaces: None,
            },
            Request::WslRestorePlan {
                job: None,
                destination: None,
                snapshot: None,
                distro: None,
                options: None,
            },
            Request::WslRestore {
                job: None,
                destination: None,
                snapshot: None,
                distro: None,
                options: None,
                replaces: None,
            },
        ];
        for request in requests {
            assert_eq!(wait_for(&request, usual), RESTORE_WAIT, "{}", request.command());
            let long = Duration::from_secs(600);
            assert_eq!(wait_for(&request, long), long, "never shorter than usual");
        }
    }
}
