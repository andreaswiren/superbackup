# Backing up to Google Drive

superbackup can put a backup repository in your Google Drive in two ways. Both
store the same thing — a Kopia repository, encrypted on this machine before
anything leaves it — and you can use either, or both.

| | Sign in with Google | The Google Drive app's folder |
|---|---|---|
| What it needs | A one-time setup in Google Cloud: 8 short steps, about 10 minutes, free | Google Drive for Desktop installed, running and signed in |
| How the data travels | Straight to Drive over HTTPS, from superbackup | Into a local folder; the Drive app uploads it afterwards |
| When is a backup really offsite? | When superbackup says the run finished | When the Drive app has finished syncing, which can be long after |
| What superbackup can see in your Drive | Only the files it creates itself | The whole synced folder, like any program on the PC |
| Works as a service, with nobody logged in | Yes | Only if the Drive app is running, which it is not without a login |
| Works on a machine without the Drive app | Yes | No |

If you are unsure: sign in with Google when you want the backup to be offsite
the moment it finishes; use the app's folder when you want nothing to set up.

The rest of this page is the long version of the wizard the window shows when
you choose **Destinations → New destination → Google Drive → Sign in with
Google**. The wizard opens each page for you; this page is for reading ahead,
for doing it from another computer, and for when something goes wrong.

## Why there is a setup at all

Google only lets a program into a Drive through an *OAuth client ID* that
belongs to a Google Cloud project. superbackup does not ship one: a client ID
shared by every installation would be one that Google could suspend for all of
them at once, and one whose secret anybody could extract from the binary. So
you create your own. It costs nothing, needs no payment method, and stays
yours.

You do this **once per Google account**. Every later destination — on this PC
or another — can reuse the saved connection.

## The eight steps

Labels in **bold** are the names on Google's pages. Google renames things in
this console from time to time; if a label has moved, the address beside each
step still goes to the right page.

### 1. Create a Google Cloud project

<https://console.cloud.google.com/projectcreate>

1. Sign in with the Google account whose Drive should hold the backups.
2. In **Project name**, type `Superbackup`. Leave **Location** as it is.
3. Press **Create** and wait a few seconds for the notification that the
   project exists.

*Done when:* the project picker at the top of the page says **Superbackup**.

If a banner offers a free trial or asks for billing, ignore it. Nothing here
needs it.

### 2. Turn on the Google Drive API

<https://console.cloud.google.com/apis/library/drive.googleapis.com>

1. Check that the project picker at the top says **Superbackup**. If it shows
   another project, choose Superbackup there first.
2. Press **Enable**.
3. Wait until the page reloads and shows the API as enabled.

*Done when:* the Google Drive API page shows it as enabled.

If you skip this, Google lets you sign in and then refuses everything after
it. superbackup checks for that the moment you sign in and sends you back
here.

### 3. Describe the app to Google

<https://console.cloud.google.com/auth/overview>

Google wants a name to show on the sign-in page. You are the only person who
will ever see it.

1. Press **Get started**.
2. **App Information**: type `Superbackup` as the app name, choose your own
   address as the **User support email**, and press **Next**.
3. **Audience**: choose **External** and press **Next**. *Internal* only
   exists for company Google Workspace accounts.
4. **Contact Information**: your own address again, then **Next**. Tick the
   box agreeing to Google's user data policy, press **Continue**, then
   **Create**.

*Done when:* the page shows app name Superbackup, your address as support
email, and audience External.

**If Google offers a "Personal" setup instead.** Some accounts are shown a
shorter personal setup. It works too, and it needs no publishing, so step 4
can be skipped. Only the Google account that created it can then sign in with
it — which, for a backup of your own PC into your own Drive, is exactly what
you want.

### 4. Publish it, so the sign-in does not expire

<https://console.cloud.google.com/auth/audience>

> **Do not skip this step.** Google starts every new External app in a trial
> state called *Testing*. While an app is in Testing, Google cancels its
> sign-ins after 7 days. Backups to Drive would stop a week from now, and
> Google would not tell you.

1. Under **Publishing status** it says Testing. Press **Publish app**.
2. Google warns that the app becomes available to any Google account. Confirm
   it. Nobody can use it without the client secret, which only superbackup
   will hold.
3. If **Publish app** is greyed out, Google wants the **Branding** page
   finished first: open it from the menu on the left, fill in what it marks as
   missing, and come back.

*Done when:* **Publishing status** says **In production** and **User type**
says External.

No review by Google is needed. superbackup asks for one narrow permission
(see [What superbackup can see](#what-superbackup-can-see-and-store)), and
Google does not require verification for it. Google may still show an
"unverified app" page when you sign in; step 7 says what to press.

### 5. Create the client ID

<https://console.cloud.google.com/auth/clients>

1. Press **Create client**.
2. **Application type**: choose **Desktop app**. With *Web application*, the
   sign-in fails.
3. **Name**: anything that tells you which PC it is for, such as
   `Superbackup on my-laptop`.
4. Press **Create**. Google shows a box with the **Client ID** and **Client
   secret**. Leave that box open.

*Done when:* the box with both values is on screen.

**Copy the secret while the box is open.** Google shows the whole client
secret only at this moment. If you close the box first, open the client from
the list and press **Add secret** to make a new one.

### 6. Paste the client ID and secret

Back in superbackup:

- **Client ID** — ends in `.apps.googleusercontent.com`.
- **Client secret** — starts with `GOCSPX-`. It is shown as dots, kept only in
  superbackup's encrypted vault, and never written to the config file or a
  log.
- **Name for this Google connection** — how it is listed under Storage
  providers, for example "Google Drive (personal)".

Or press **Import Google's JSON file instead** and choose the file the
**Download JSON** button in Google's box gives you; it holds both values.
Delete that file afterwards — it contains the secret in plain text.

superbackup checks the shape of both values before letting you continue. If
you paste the secret into the Client ID box it says so.

### 7. Sign in with Google

Press **Sign in with Google**. Your default browser opens Google's own sign-in
page; superbackup never sees your Google password. Google shows, in this
order:

1. **Choose an account.** Pick the one whose Drive should hold the backups.
2. **"Google hasn't verified this app."** You may not be shown this. If you
   are, it is expected: it is your own project, and Google has not reviewed
   it. Press **Advanced**, then **Go to Superbackup (unsafe)**. Google puts
   "unsafe" on every app it has not reviewed.
3. **"Superbackup wants access."** One permission is listed: the Drive files
   you use with this app, and no others. Approve it.

The browser then says you can close the tab, and superbackup moves on by
itself. While it waits, superbackup listens on this PC only (`127.0.0.1`, a
port chosen for this one sign-in) and gives up after 5 minutes.

### 8. Folder and finish

superbackup reads back which account signed in, creates
`Superbackup/<this machine>` in your Drive, and shows four checks:

- Google accepted the client ID and secret
- Drive API is on
- Folder is writable
- Google put no expiry on this sign-in

The last one matters. If Google *did* put an expiry on the sign-in, the page
shows the date and a button back to step 4: that is what Google does while the
app is still in Testing.

**Next: encryption** takes you to the ordinary destination form, where the
repository's encryption is chosen and its key is shown for you to write down.

## When Google says no

Refusals that Google reports to superbackup take you straight to the step that
fixes them. Some appear only in the browser, where superbackup cannot read
them:

| The browser shows | What it means | Fix |
|---|---|---|
| `redirect_uri_mismatch` | The client is not a Desktop app | Step 5: create a new client with application type **Desktop app** |
| "…has not completed the Google verification process" | The app is still in Testing | Step 4: publish the app |
| "The OAuth client was not found" | The client ID has a typo, or the client was deleted | Step 6: paste the ID again; if the client is gone, step 5 |
| `client_user_mismatch` | A client from Google's personal setup, opened with a different Google account | Step 7: sign in with the account that created it |

And the ones Google reports to superbackup, which it explains itself:

| superbackup says | Fix |
|---|---|
| The Google Drive API is not switched on in the Google Cloud project this client belongs to | Step 2 |
| Google did not accept the client ID and client secret together | Step 6: paste both again, or make a new secret in step 5 |
| Google signed you in but did not hand over the long-lived sign-in | Step 7: sign in again |
| The sign-in was cancelled on Google's page | Step 7: sign in again |
| Google refused the sign-in (the account belongs to an organisation that restricts apps) | Use a personal Google account, or ask the organisation's administrator |
| This Google Drive is full | Free up space in Drive, or buy more from Google |

Signing in again to a connection that destinations already use must be done
with **the same Google account**. A different account's Drive does not contain
the backup folder, so superbackup refuses the switch instead of leaving every
destination pointing at nothing.

### Later on

- **"Google no longer accepts superbackup's sign-in for this account."** A
  backup run reports this when Google stops honouring the stored sign-in.
  Open **Storage providers**, choose the Google connection, and press **Sign
  in again**. No setup is repeated. The usual causes: the app was left in
  Testing (7 days), you removed superbackup's access in your Google account,
  or the sign-in went unused for six months.
- **Google deletes OAuth clients that have not been used for six months.** A
  machine that backs up regularly never meets this. One that was switched off
  for half a year might: create a new client (step 5), then sign in again
  with it.

## What superbackup can see and store

- **Permission requested:** `drive.file` only. With it, a program can see and
  change the files and folders *it created* and nothing else. Your documents,
  photos and other folders are invisible to superbackup, and it cannot list
  them even by accident.
- **A consequence:** superbackup has to create its own folder. It cannot use a
  folder you made in Drive by hand, because it cannot see it. You may rename
  or move the folder it created; deleting it deletes the backup.
- **Stored in the vault** (encrypted with your master passphrase): the client
  secret, and the long-lived sign-in ("refresh token") Google issues.
- **Stored in the config file** (not secret): the client ID, the e-mail
  address of the account, the folder's ID and path, and when the sign-in
  happened.
- **Given to Kopia:** while a backup, restore or check is running, Kopia needs
  the sign-in. superbackup writes it to a file only the current user can
  read, in its own data directory, hands Kopia the file's location through an
  environment variable — never on the command line — and deletes the file when
  Kopia has finished. Anything left there by a crash is removed at the next
  start.
- **What Google learns:** that a client you own is reading and writing files
  in a folder of your Drive, how much, and when. Not what is in them: the
  repository is encrypted before upload.

To take access away, open <https://myaccount.google.com/linkedapps>, choose
Superbackup, and remove it. Backups to Drive stop at once and nothing in Drive
is deleted.

## From the command line

The same sign-in, without the window:

```bash
# With the file from Google's "Download JSON" button (holds ID and secret)
superbackup provider google-sign-in --client-file ~/Downloads/client_secret_….json --name "Google Drive"

# Or with the ID; the secret is asked for and never taken as an argument
superbackup provider google-sign-in --client-id 1234-abc.apps.googleusercontent.com

# Then a destination in that account's Drive
superbackup destination add --google-drive "Google Drive" --name drive-offsite

# Later, when a sign-in has expired
superbackup provider google-sign-in --provider "Google Drive"
```

The command prints an address and waits. Open it **in a browser on the same
machine**: Google sends its answer to `127.0.0.1`, which is the browser's own
computer. For a server with no desktop, forward the port the address names
over SSH (`ssh -L PORT:127.0.0.1:PORT server`) and open the address on the
machine you are sitting at.

## The other route: the Google Drive app's folder

Choose **Use the Google Drive app on this PC** in the same chooser.
superbackup finds the folder Google Drive for Desktop syncs and puts the
repository inside it. Nothing is set up in Google Cloud.

A backup made this way is offsite only once the Drive app has uploaded it.
superbackup reports the run as finished when the files are written to the
folder, which can be long before that. The window says what it found about
the folder — which account, and whether the app keeps files on this PC or
streams them — when you pick it.

## A note on Kopia

Kopia, the engine underneath, lists its Google Drive backend as not actively
maintained. It works today. If that ever changes, the Drive app's folder is
the other route.
