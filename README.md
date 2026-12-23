# Budget

A private budget tracker for Android, made for peso paydays. It sets aside bills, loans and card dues first, then shows the one number that is safe to spend until the next pay.

**[See it and download it](https://malon0825.github.io/budget-tracker/)** · [All releases](https://github.com/Malon0825/budget-tracker/releases)

## What it does

- Safe to spend until the next pay, and a budget for each day
- Quick add in a few taps, or by typing or saying it in English or Taglish
- Payments log themselves from GCash, Maya, ShopeePay, RCBC and BPI messages, if you allow it
- Receipt scanning that checks the total and marks what it isn't sure of
- Loans, PayLater and cards, with a debt-free date
- Savings goals in levels, reports, reminders, a home screen widget and encrypted backups

## Privacy

Records stay on the phone in an encrypted database. There is no account, no server and no analytics. The app uses the network for two things only: downloading optional on-device AI models, and Deepgram audio for Live voice, which needs your own key.

## Install

Android 8 or newer, 64-bit. Download `Budget.apk` from the [latest release](https://github.com/Malon0825/budget-tracker/releases/latest), open it, and allow your browser to install apps if Android asks. A newer version installs over the old one and keeps your data.

## Build

Rust and Tauri v2 with a Svelte 5 frontend. All money is integer centavos, and all money math is in Rust.

| Folder | What is in it |
|---|---|
| `crates/core` | Money, dates, budgets, status rules |
| `crates/db` | Encrypted SQLite storage and the view data |
| `crates/ai` | On-device models, parsing, the number guard |
| `app` | The Svelte screens, the Tauri shell and the Kotlin plugins |

You need Rust 1.92, Node, the Android SDK and NDK 28 or newer. On Windows, from Git Bash:

```bash
. scripts/host-env.sh
cargo test --workspace
```

```bash
. scripts/android-env.sh
cd app
npm ci
npm run tauri -- android build --apk --target aarch64
```

`index.html` and `site/` are the web page.

Budget gives general information about your own numbers. It is not financial advice, and it never moves money.
