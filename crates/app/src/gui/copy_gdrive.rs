//! Every string the Google Drive setup shows.
//!
//! Kept apart from `copy.rs` because it is one self-contained piece of
//! writing: an eight-step guide through somebody else's web console. The
//! names of Google's buttons and pages appear here and nowhere else, so when
//! Google renames one — it has renamed this part of its console more than
//! once — there is a single file to correct.
//!
//! ## The conventions the text follows
//!
//! * `**Name**` marks the exact label of something on Google's page. The
//!   wizard draws it in a stronger weight; nothing else is ever bold.
//! * A step says what to press and what the page shows afterwards, and does
//!   not describe anything it has not been checked against. Where Google's
//!   wording could not be confirmed (the confirmation dialog on publishing,
//!   the final button of the consent page) the instruction names the action
//!   rather than guessing at a label that would then be wrong on screen.
//! * Nothing here promises what superbackup cannot observe. Whether the app
//!   is published is Google's knowledge; what superbackup knows is whether
//!   Google put an expiry on the sign-in, and that is what the last step says.

use superbackup_core::google::SetupStep;

/// The long-form guide, for the "Open the full guide" link.
pub const GUIDE_URL: &str =
    "https://github.com/andreaswiren/superbackup/blob/main/docs/GOOGLE_DRIVE.md";

/// The destination kind, in the editor's chooser and the job wizard's list.
/// Short, because it is the fifth segment of a control that was already wide.
pub const KIND_TRADE_OFF: &str =
    "Offsite in your own Google Drive, by signing in or through the Drive app's folder. Limited \
     by your Google storage.";
pub const KIND_PILL: &str = "Google Drive";

// ---------------------------------------------------------------------------
// The route chooser
// ---------------------------------------------------------------------------

pub mod chooser {
    pub const TITLE: &str = "How should superbackup reach Google Drive?";
    pub const LEAD: &str =
        "There are two ways. Both put the backup in your own Drive, encrypted before it leaves \
         this PC. You can add the other one later.";

    pub const SAVED_BODY: &str = "Already set up and signed in. Nothing more to do in Google.";
    pub const SAVED_NOT_SIGNED_IN: &str =
        "Set up, but not signed in. Signing in takes about a minute.";

    pub const API_TITLE: &str = "Sign in with Google";
    pub const API_SUBTITLE: &str = "Straight to Drive, over the internet";
    pub const API_POINTS: [(bool, &str); 4] = [
        (true, "Works without the Google Drive app"),
        (true, "A backup is finished when superbackup says so: nothing is left waiting to sync"),
        (true, "Superbackup can only see the files it creates itself"),
        (false, "Needs a one-time setup in Google Cloud: 8 short steps, about 10 minutes, free"),
    ];
    pub const API_BUTTON: &str = "Set it up";
    pub const API_BUTTON_ANOTHER: &str = "Set up another account";

    pub const APP_TITLE: &str = "Use the Google Drive app on this PC";
    pub const APP_SUBTITLE: &str = "Through the folder it already syncs";
    pub const APP_POINT_NOTHING: &str = "Nothing to set up";
    pub const APP_FOUND: &str = "Found on this PC:";
    pub const APP_POINTS: [(bool, &str); 2] = [
        (false, "Needs Google Drive for Desktop running and signed in"),
        (
            false,
            "Files reach Google when the app syncs them, which can be long after the backup ends",
        ),
    ];
    pub const APP_BUTTON: &str = "Use this folder";
    pub const APP_MISSING: &str =
        "Google Drive for Desktop was not found on this PC. Install it and sign in, or choose a \
         folder by hand under \"Repository in a local folder\".";

    pub const WHY_TITLE: &str = "Why does signing in need a setup?";
    pub const WHY_BODY: &str =
        "Google only lets a program into a Drive through a \u{201c}client ID\u{201d} that belongs \
         to a Google Cloud project. Superbackup does not ship one, so you create your own. It \
         costs nothing, it stays yours, and this wizard opens every page for you and says what \
         to press.";

    pub fn use_saved(name: &str) -> String {
        format!("Use {name}")
    }
}

// ---------------------------------------------------------------------------
// The wizard frame
// ---------------------------------------------------------------------------

pub mod frame {
    pub const TITLE: &str = "Set up Google sign-in";
    pub const RAIL_NOTE: &str =
        "You do this once per Google account. The next destination reuses it.";
    pub const BACK: &str = "Back";
    pub const CONTINUE: &str = "Continue";
    pub const CANCEL: &str = "Cancel setup";
    pub const GUIDE: &str = "Open the full guide";
    pub const OPEN_PAGE: &str = "Open this page in your browser";
    pub const COPY_ADDRESS: &str = "Copy the address";
    pub const DONE_BOX: &str = "What the page should show when you are done";
    pub const CLICK_TO_COPY: &str = "Click to copy";
    pub const NOT_OPENED: &str = "The browser could not be opened. Copy the address instead.";

    pub fn step_of(number: usize) -> String {
        format!("Step {number} of 8")
    }

    pub fn go_to_step(number: usize) -> String {
        format!("Step {number}")
    }
}

/// What a step shows beside its instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteKind {
    Info,
    Warning,
}

#[derive(Debug, Clone, Copy)]
pub struct Note {
    pub kind: NoteKind,
    pub title: &'static str,
    pub body: &'static str,
}

/// One of the five steps that happen in Google's console.
///
/// The other three — paste, sign in, done — are forms and live states, not
/// instructions, and are drawn by the wizard itself from the strings further
/// down.
#[derive(Debug, Clone, Copy)]
pub struct ConsoleStep {
    pub title: &'static str,
    pub why: &'static str,
    /// Shown above the instructions when the step must not be skipped.
    pub warning: Option<Note>,
    /// The page to open. Shown in full beside the button, because an address
    /// a person can read is one they can also type on another device.
    pub url: &'static str,
    pub instructions: &'static [&'static str],
    /// A value to type into Google's page, offered as a click-to-copy chip:
    /// the field it goes in, and the value. `{machine}` is replaced.
    pub chip: Option<(&'static str, &'static str)>,
    /// What the page shows afterwards: a label and the value beside it.
    pub done: &'static [(&'static str, &'static str)],
    pub note: Option<Note>,
}

/// The label of a step in the rail.
pub fn rail_label(step: SetupStep) -> &'static str {
    match step {
        SetupStep::Project => "Create a Google project",
        SetupStep::DriveApi => "Turn on the Drive API",
        SetupStep::Consent => "Describe the app",
        SetupStep::Publish => "Publish it",
        SetupStep::Client => "Create the client",
        SetupStep::Paste => "Paste the ID and secret",
        SetupStep::SignIn => "Sign in with Google",
        SetupStep::Done => "Folder and finish",
    }
}

/// How much is left, shown beside Continue.
pub fn time_left(step: SetupStep) -> &'static str {
    match step {
        SetupStep::Project => "About 10 minutes left",
        SetupStep::DriveApi => "About 8 minutes left",
        SetupStep::Consent => "About 7 minutes left",
        SetupStep::Publish => "About 5 minutes left",
        SetupStep::Client => "About 4 minutes left",
        SetupStep::Paste => "About 2 minutes left",
        SetupStep::SignIn => "About a minute left",
        SetupStep::Done => "All done",
    }
}

/// The instructions for a step that happens in Google's console.
pub fn console_step(step: SetupStep) -> Option<ConsoleStep> {
    Some(match step {
        SetupStep::Project => ConsoleStep {
            title: "Create a Google Cloud project",
            why: "A project is the container Google keeps your client ID in. It is free and \
                  nothing in this setup needs a payment method.",
            warning: None,
            url: "https://console.cloud.google.com/projectcreate",
            instructions: &[
                "Sign in with the Google account whose Drive should hold the backups.",
                "In **Project name**, type the name below. Leave **Location** as it is.",
                "Press **Create** and wait a few seconds for the notification that the project \
                 exists.",
            ],
            chip: Some(("Project name", "Superbackup")),
            done: &[("Project picker, top of the page", "Superbackup")],
            note: Some(Note {
                kind: NoteKind::Info,
                title: "Google may offer a free trial",
                body: "If a banner asks you to start a trial or add billing, ignore it. Nothing \
                       here needs it.",
            }),
        },
        SetupStep::DriveApi => ConsoleStep {
            title: "Turn on the Google Drive API",
            why: "A new project is not allowed to talk to Drive until you switch that on. It is \
                  one button.",
            warning: None,
            url: "https://console.cloud.google.com/apis/library/drive.googleapis.com",
            instructions: &[
                "Check that the project picker at the top says **Superbackup**. If it shows \
                 another project, choose Superbackup there first.",
                "Press **Enable**.",
                "Wait until the page reloads and shows the API as enabled.",
            ],
            chip: None,
            done: &[("Google Drive API", "Enabled")],
            note: Some(Note {
                kind: NoteKind::Info,
                title: "If you skip this",
                body: "Google lets you sign in and then refuses everything after it. Superbackup \
                       checks for that the moment you sign in, and brings you back to this step.",
            }),
        },
        SetupStep::Consent => ConsoleStep {
            title: "Describe the app to Google",
            why: "Google wants a name to show on the sign-in page. You are the only person who \
                  will ever see it.",
            warning: None,
            url: "https://console.cloud.google.com/auth/overview",
            instructions: &[
                "Press **Get started**.",
                "**App Information**: type the app name below, choose your own address as the \
                 **User support email**, and press **Next**.",
                "**Audience**: choose **External** and press **Next**. Internal only exists for \
                 company Google Workspace accounts.",
                "**Contact Information**: your own address again, then **Next**. Tick the box \
                 agreeing to Google's user data policy, press **Continue**, then **Create**.",
            ],
            chip: Some(("App name", "Superbackup")),
            done: &[
                ("App name", "Superbackup"),
                ("Support email", "Your address"),
                ("Audience", "External"),
            ],
            note: Some(Note {
                kind: NoteKind::Info,
                title: "If Google offers a \u{201c}Personal\u{201d} setup instead",
                body: "Some accounts are shown a shorter personal setup. It works too, and it \
                       needs no publishing, so step 4 can be skipped. Only the Google account \
                       that created it can then sign in with it.",
            }),
        },
        SetupStep::Publish => ConsoleStep {
            title: "Publish it, so the sign-in does not expire",
            why: "Google starts every new app in a trial state called Testing. One button moves \
                  it out.",
            warning: Some(Note {
                kind: NoteKind::Warning,
                title: "Do not skip this step",
                body: "While the app is in Testing, Google cancels the sign-in after 7 days. \
                       Backups to Drive would stop a week from now, and Google would not tell \
                       you.",
            }),
            url: "https://console.cloud.google.com/auth/audience",
            instructions: &[
                "Under **Publishing status** it says Testing. Press **Publish app**.",
                "Google warns that the app becomes available to any Google account. Confirm it. \
                 Nobody can use it without the client secret, which only superbackup will hold.",
                "If **Publish app** is greyed out, Google wants the **Branding** page finished \
                 first: open it from the menu on the left, fill in what it marks as missing, \
                 and come back here.",
            ],
            chip: None,
            done: &[("Publishing status", "In production"), ("User type", "External")],
            note: Some(Note {
                kind: NoteKind::Info,
                title: "No review by Google is needed",
                body: "Superbackup asks for one narrow permission, and Google does not require \
                       verification for it. Google may still show an \u{201c}unverified \
                       app\u{201d} page when you sign in; step 7 shows what to press.",
            }),
        },
        SetupStep::Client => ConsoleStep {
            title: "Create the client ID",
            why: "This is the ID and secret superbackup signs in with. The application type \
                  matters: it must be Desktop app.",
            warning: None,
            url: "https://console.cloud.google.com/auth/clients",
            instructions: &[
                "Press **Create client**.",
                "**Application type**: choose **Desktop app**. With Web application, the sign-in \
                 fails.",
                "**Name**: anything that tells you which PC it is for. The one below will do.",
                "Press **Create**. Google shows a box with the **Client ID** and **Client \
                 secret**. Leave that box open and come back here.",
            ],
            chip: Some(("Name", "Superbackup on {machine}")),
            done: &[("Box on screen", "Client ID and Client secret")],
            note: Some(Note {
                kind: NoteKind::Warning,
                title: "Copy the secret while the box is open",
                body: "Google shows the whole client secret only at this moment. If you close \
                       the box first, open the client from the list and press \u{201c}Add \
                       secret\u{201d} to make a new one.",
            }),
        },
        SetupStep::Paste | SetupStep::SignIn | SetupStep::Done => return None,
    })
}

// ---------------------------------------------------------------------------
// Step 6: paste
// ---------------------------------------------------------------------------

pub mod paste {
    pub const TITLE: &str = "Paste the client ID and secret";
    pub const WHY: &str =
        "Copy both from the box Google is showing and paste them here. Superbackup checks their \
         shape before it lets you continue.";
    pub const CLIENT_ID: &str = "Client ID";
    pub const CLIENT_ID_PLACEHOLDER: &str = "123456789012-abc\u{2026}.apps.googleusercontent.com";
    pub const CLIENT_ID_OK: &str = "This has the shape of a Google client ID.";
    pub const CLIENT_SECRET: &str = "Client secret";
    pub const CLIENT_SECRET_PLACEHOLDER: &str = "GOCSPX-\u{2026}";
    pub const CLIENT_SECRET_HELP: &str =
        "Starts with GOCSPX-. Kept only in superbackup's encrypted vault. It is never written \
         to the config file or a log, and this box shows it as dots.";
    pub const NAME: &str = "Name for this Google connection";
    pub const NAME_HELP: &str =
        "Shown in Storage providers. Other destinations can pick it and skip this whole setup.";
    pub const NAME_DEFAULT: &str = "Google Drive";
    pub const NAME_EMPTY: &str = "Give the connection a name, so you can pick it again later.";
    pub const IMPORT: &str = "Import Google's JSON file instead";
    pub const IMPORT_HELP: &str =
        "The Download JSON button in Google's box gives you one file with both values.";
    pub const IMPORTED: &str = "Both values were read from the file.";
    pub const IMPORT_UNREADABLE: &str = "That file could not be read.";

    pub fn name_taken(name: &str) -> String {
        format!("A storage provider called \"{name}\" already exists. Choose another name.")
    }
}

// ---------------------------------------------------------------------------
// Step 7: sign in
// ---------------------------------------------------------------------------

pub mod sign_in {
    pub const TITLE: &str = "Sign in with Google";
    pub const WHY: &str =
        "Your browser opens Google's own sign-in page. Superbackup never sees your Google \
         password.";
    pub const BUTTON: &str = "Sign in with Google";
    pub const BUTTON_HELP: &str =
        "Opens your default browser. Nothing is granted until you approve it there.";
    pub const STARTING: &str = "Getting ready\u{2026}";
    pub const WAITING: &str = "Your browser is open. Waiting for you to approve in Google\u{2026}";
    pub const WAITING_HELP: &str = "Listening on this PC only. Gives up after 5 minutes.";
    pub const CANCEL: &str = "Cancel";
    pub const OPEN_AGAIN: &str = "Open the page again";
    pub const COPY_ADDRESS: &str = "Copy the sign-in address";
    pub const CANCELLED: &str = "The sign-in was cancelled. Nothing was stored.";
    pub const LOCKED: &str =
        "Superbackup is locked, and a sign-in has to be stored in its vault. Unlock it and \
         press the button again.";

    pub const EXPECT_TITLE: &str = "What Google will show you, in this order";
    /// A heading and what to do about it. `**…**` marks Google's own labels.
    pub const EXPECT: [(&str, &str); 3] = [
        ("Choose an account.", "Pick the one whose Drive should hold the backups."),
        (
            "\u{201c}Google hasn\u{2019}t verified this app.\u{201d}",
            "You may not be shown this. If you are, it is expected: it is your own project, and \
             Google has not reviewed it. Press **Advanced**, then **Go to Superbackup \
             (unsafe)**. Google puts \u{201c}unsafe\u{201d} on every app it has not reviewed.",
        ),
        (
            "\u{201c}Superbackup wants access.\u{201d}",
            "One permission is listed: the Drive files you use with this app, and no others. \
             Approve it.",
        ),
    ];
    pub const EXPECT_END: &str =
        "The browser says you can close the tab. This window moves on by itself.";

    pub const REFUSED_TITLE: &str = "If Google says no";
    pub const REFUSED_BODY: &str =
        "When Google tells superbackup why \u{2014} the Drive API is off, the secret is wrong, \
         you pressed Cancel \u{2014} it takes you to the step that fixes it. Some refusals \
         appear only in the browser, where superbackup cannot read them. If the browser shows \
         one of these, press the step beside it:";

    pub const SENT_BACK_TITLE: &str = "Google did not accept the sign-in";
    pub const SENT_BACK_HINT: &str =
        "This is the step that fixes it. When it is done, go on to step 7 and sign in again.";
    pub const DISMISS: &str = "Dismiss";
    pub const OPEN_NAMED: &str = "Open the page Google named, for your project";
    pub const TRY_AGAIN: &str = "Sign in again";
}

// ---------------------------------------------------------------------------
// Step 8: done
// ---------------------------------------------------------------------------

pub mod done {
    pub const TITLE: &str = "Google Drive is connected";
    pub const WHAT: &str = "What was set up";
    pub const ACCOUNT: &str = "Account";
    pub const ACCOUNT_HELP: &str =
        "Read back from Google after sign-in, so you can see it is the right one.";
    pub const FOLDER: &str = "Folder";
    pub const FOLDER_CREATED: &str =
        "Created by superbackup just now. One folder per PC, named like your other destinations.";
    pub const FOLDER_FOUND: &str =
        "Already there from an earlier setup with this client, so superbackup uses it again.";
    pub const FOLDER_HAS_REPOSITORY: &str =
        "It already holds a backup repository. The next page connects to it instead of making \
         a new one, and needs the encryption key it was created with.";
    pub const FOLDER_WORKING: &str = "Making the folder in your Drive\u{2026}";
    pub const FOLDER_RETRY: &str = "Try again";
    pub const ACCESS: &str = "Access";
    pub const ACCESS_VALUE: &str = "Only files superbackup creates";
    pub const ACCESS_HELP: &str =
        "The rest of your Drive is invisible to it. You can revoke it any time in your Google \
         account.";
    pub const SAVED_AS: &str = "Saved as";
    pub const SAVED_AS_HELP: &str =
        "Secret and sign-in are in the vault. The next Google Drive destination picks this and \
         skips the setup.";

    pub const CHECK_CLIENT: &str = "Google accepted the client ID and secret";
    pub const CHECK_API: &str = "Drive API is on";
    pub const CHECK_FOLDER: &str = "Folder is writable";
    pub const CHECK_NO_EXPIRY: &str = "Google put no expiry on this sign-in";
    pub const EXPIRY_TITLE: &str = "This sign-in will stop working";
    pub const EXPIRY_BUTTON: &str = "Back to step 4";

    pub const UPSTREAM_TITLE: &str = "Good to know";
    pub const UPSTREAM_BODY: &str =
        "Kopia, the engine underneath, lists its Google Drive support as not actively \
         maintained. It works today. If that ever changes, the Google Drive app folder is the \
         other route, and superbackup will say so here.";

    pub const NEXT: &str = "Next: encryption";
    pub const BACK_TO_DESTINATION: &str = "Back to the destination";
    pub const BACK_TO_PROVIDERS: &str = "Done";

    pub fn folder_trail(path: &str) -> String {
        let mut out = String::from("My Drive");
        for part in path.split('/').filter(|p| !p.is_empty()) {
            out.push_str(" \u{203a} ");
            out.push_str(part);
        }
        out
    }

    pub fn check_expiry(when: &str) -> String {
        format!("Google gave this sign-in an expiry: {when}")
    }

    pub fn expiry_body(when: &str) -> String {
        format!(
            "Google says it ends on {when}. That is what it does while the app is still in \
             Testing: backups to Drive would stop on that day. Publish the app in step 4, then \
             sign in once more."
        )
    }
}

// ---------------------------------------------------------------------------
// The destination editor's Google Drive panel, and the account page
// ---------------------------------------------------------------------------

pub mod editor {
    pub const TITLE: &str = "Google Drive";
    pub const ACCOUNT: &str = "Signed in as";
    pub const NOT_SIGNED_IN: &str = "Not signed in";
    pub const FOLDER: &str = "Folder in Drive";
    pub const FOLDER_PENDING: &str = "Making this PC's folder in your Drive\u{2026}";
    pub const FOLDER_MISSING: &str =
        "No folder has been made in Drive yet, so there is nowhere to put the backup.";
    pub const FOLDER_MAKE: &str = "Make the folder";
    pub const FOLDER_HELP: &str =
        "Superbackup makes this folder itself, because its sign-in can only see folders it \
         created. Renaming or moving it in Drive is fine; deleting it deletes the backup.";
    pub const SIGN_IN_AGAIN: &str = "Sign in again";
    pub const SIGN_IN: &str = "Sign in with Google";
    pub const CHANGE_ACCOUNT: &str = "Use a different account";
    pub const CHECK: &str = "Check the sign-in";
    pub const CHECKING: &str = "Asking Google\u{2026}";
    pub const ACCOUNT_GONE: &str =
        "The Google account this destination signs in with is no longer in superbackup.";
    pub const ACCOUNT_GONE_BODY: &str =
        "Choose how to reach Google Drive again. The backups already in Drive are not touched.";
    pub const CHOOSE_AGAIN: &str = "Choose again";
    pub const UPSTREAM: &str =
        "Kopia lists its Google Drive support as not actively maintained. It works today; the \
         Google Drive app folder is the other route if that ever changes.";

    pub const CLIENT_ID: &str = "Client ID";
    pub const SIGNED_IN_AT: &str = "Signed in";
    pub const EXPIRES: &str = "Sign-in ends";
    pub const USED_BY: &str = "Used by";
    pub const REVOKE: &str = "Manage in your Google account";
    pub const ACCOUNT_PAGE_LEAD: &str =
        "A Google account superbackup is signed in to, through your own client. Any number of \
         destinations can use it.";

    pub fn expires_soon(when: &str) -> String {
        format!(
            "Google ends this sign-in on {when}, which is what it does while the app is in \
             Testing. Publish the app, then sign in again, or backups to Drive stop that day."
        )
    }

    pub fn expired(when: &str) -> String {
        format!(
            "Google ended this sign-in on {when}. Backups to Drive are failing until you sign \
             in again."
        )
    }

    pub fn used_by(count: usize) -> String {
        match count {
            0 => "No destination yet".to_string(),
            1 => "1 destination".to_string(),
            n => format!("{n} destinations"),
        }
    }
}

pub mod valid {
    pub const NO_ACCOUNT: &str =
        "Choose how to reach Google Drive: sign in, or use the Drive app's folder.";
    pub const NO_FOLDER: &str =
        "The folder in Drive has not been made yet. Press \"Make the folder\" below.";
}

pub mod toast {
    pub fn signed_in(email: &str) -> String {
        format!("Signed in to Google Drive as {email}.")
    }

    pub fn account_ok(detail: &str) -> String {
        detail.to_string()
    }

    pub fn account_failed(name: &str, detail: &str) -> String {
        format!("\"{name}\" could not reach Google Drive. {detail}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The five console steps are the ones Google's pages exist for; the
    /// other three are superbackup's own.
    #[test]
    fn exactly_the_console_steps_have_console_instructions() {
        for step in SetupStep::ALL {
            let in_console = matches!(
                step,
                SetupStep::Project
                    | SetupStep::DriveApi
                    | SetupStep::Consent
                    | SetupStep::Publish
                    | SetupStep::Client
            );
            assert_eq!(console_step(step).is_some(), in_console, "{step:?}");
        }
    }

    /// The brief for a step: one sentence of why, two to four instructions,
    /// a page to open, and what "done" looks like.
    #[test]
    fn every_console_step_is_complete_and_short() {
        for step in SetupStep::ALL {
            let Some(copy) = console_step(step) else { continue };
            assert!(
                (2..=4).contains(&copy.instructions.len()),
                "{step:?} has {} instructions",
                copy.instructions.len()
            );
            assert!(!copy.done.is_empty(), "{step:?} does not say what done looks like");
            assert!(copy.url.starts_with("https://console.cloud.google.com/"), "{step:?}");
            assert!(!copy.why.is_empty() && !copy.title.is_empty());
        }
    }

    /// A stray `**` would draw half a sentence in bold.
    #[test]
    fn every_bold_marker_is_closed() {
        let mut all: Vec<&str> = Vec::new();
        for step in SetupStep::ALL {
            if let Some(copy) = console_step(step) {
                all.extend(copy.instructions);
            }
        }
        all.extend(sign_in::EXPECT.iter().map(|(_, body)| *body));
        for text in all {
            assert_eq!(text.matches("**").count() % 2, 0, "unbalanced ** in {text:?}");
        }
    }

    /// Step 4 is the one that costs a week of backups when skipped, and the
    /// only one that says so before its instructions.
    #[test]
    fn the_publish_step_carries_the_seven_day_warning() {
        let publish = console_step(SetupStep::Publish).expect("a console step");
        let warning = publish.warning.expect("a warning card");
        assert_eq!(warning.kind, NoteKind::Warning);
        assert!(warning.body.contains("7 days"));
        for step in SetupStep::ALL {
            if step != SetupStep::Publish {
                assert!(console_step(step).is_none_or(|c| c.warning.is_none()));
            }
        }
    }

    #[test]
    fn a_folder_path_reads_as_a_trail_from_my_drive() {
        assert_eq!(
            done::folder_trail("Superbackup/awpc34-3d27b710"),
            "My Drive \u{203a} Superbackup \u{203a} awpc34-3d27b710"
        );
    }

    /// Nothing the wizard shows may claim to know that the app is published:
    /// Google does not tell superbackup that.
    #[test]
    fn the_last_check_states_what_was_observed_not_what_was_inferred() {
        assert!(!done::CHECK_NO_EXPIRY.to_lowercase().contains("published"));
        assert!(done::CHECK_NO_EXPIRY.contains("no expiry"));
    }
}
