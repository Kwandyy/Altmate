<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/logo-dark.png">
    <img src="docs/logo-light.png" alt="Altmate" width="330">
  </picture>

  <h1>Altmate: Roblox Account Manager and Multi-Launcher</h1>

  <p><b>All your Roblox accounts in one window. One button, and they are on the same server.</b></p>

  <p>
    <a href="../../releases/latest"><b>Download for Windows</b></a> &nbsp;|&nbsp;
    <a href="#how-to-start">How to start</a> &nbsp;|&nbsp;
    <a href="CHANGELOG.md">What's new</a> &nbsp;|&nbsp;
    <a href="../../issues/new/choose">Report a problem</a>
  </p>
</div>

![The home page of Altmate](docs/home.png)

Altmate is a free Roblox account manager and multi-launcher with open code for Windows 10 and 11, made by **Kwandy**. It was born from a simple need: testing your own game takes several players, and signing in and out four times is no fun.

> [!IMPORTANT]
> Altmate is an unofficial app. It is not affiliated with, endorsed or supported by Roblox Corporation. Roblox does not officially support several clients at the same time, so use it at your own risk and preferably not with your main account.

## How to start

1. Download `Altmate.zip` from [Releases](../../releases/latest), unpack it to any folder and run `Altmate.exe`. There is nothing to install.
2. Close Roblox, including its icon by the clock.
3. Press **+ Add** and sign in on the Roblox page. Repeat for every account.
4. Open the **Launch** page and do what the picture shows.

![How to launch several accounts](docs/launch.png)

<details>
<summary><b>Windows shows a blue SmartScreen warning</b></summary>

The app has no paid signature, so Windows does not know it yet. Press **More info**, then **Run anyway**. You can compare the file with the `.sha256` next to it in Releases or build the app yourself.
</details>

<details>
<summary><b>The sign-in page does not open</b></summary>

It needs Microsoft Edge WebView2. Windows 11 and updated Windows 10 already have it. If yours does not, get it from [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/).
</details>

## What it can do

### Bring everyone to one server

The first account joins, Altmate finds out its server, and the rest follow. Private servers, a specific server or joining a player work too. The server browser shows players, ping and FPS.

### Run on a weak computer

**Feather mode** is one button: lowest graphics, low FPS, small windows and only as many of them as your memory can take. Turn it off and everything goes back to how it was. If memory runs low, launching waits instead of freezing the computer.

![The Performance page](docs/performance.png)

### Keep the windows in order

Pick a grid and see it before you apply it. Pin windows to their places, use hotkeys, make Roblox windows as small as 200 × 150.

![Nine accounts in one game, their windows arranged in a 3 by 3 grid](docs/layout.png)

<sub>Taken with demo accounts and test windows, so the CPU and memory numbers are only examples.</sub>

### Look the way you like

Nine themes, from plain black, white and gray to glass and color. Or choose your own colors.

![Four of the nine themes](docs/themes.png)

### And also

| | |
| --- | --- |
| **Auto-restart** | A crashed or kicked account returns to its game. An account you closed yourself stays closed. |
| **Anti-AFK** | Accounts stay in the game while you are away. |
| **Main account** | The window you play in runs at full power, the rest save the CPU. |
| **Presets** | Save who is running, where and with which settings, and bring it all back with one button. |
| **Monitor** | CPU and memory of every client, graphs for the last hour, closing of frozen clients. |
| **Macros** | Record the mouse and keyboard once, play it in one window or in all of them in turn. |
| **Games and favorites** | Find a game by name inside the app and keep the ones you play at hand. |
| **Groups and search** | Sort accounts into groups, give them aliases, find any of them in a second. |
| **Outfits** | Look at the saved outfits of a player and put one on your account. |
| **Hidden usernames** | “Account 1”, “Account 2” instead of real names, handy for recording videos. |
| **Backup** | Move your accounts to another computer in one file protected by a password. |
| **Alerts** | Discord messages when an account crashes, a window closes or restarting does not help. |
| **Five languages** | English, Spanish, Portuguese, Russian and Ukrainian. Change it in **Settings**. |

## Is it safe

- **Your password stays with Roblox.** You sign in on the Roblox page itself. Altmate stores only the session, encrypted for your Windows user.
- **No telemetry.** The app talks only to `roblox.com` and takes pictures from `rbxcdn.com`. Two things are optional: Discord alerts (`discord.com`) and the update check once a day (`api.github.com`).
- **The code is open.** Every release is built by GitHub from this repository.

Your data is in `%LocalAppData%\RbxAccounts` (the first name of the app). **Never send anyone `accounts.dat` or a backup.** If you need help, use **Settings**, **Collect a report…**: that file has no sessions, usernames or private links.

## Good to know

- Altmate has no account limit of its own: launch as many as your computer can handle. The number depends on your memory, processor, graphics card and the game itself. **Feather mode** helps fit more accounts, even on a weaker computer.
- Voidstrap, Bloxstrap and Fishstrap are bypassed, because they close the previous window or ask for confirmation. You can switch this in the settings.
- Close accounts through the app: right-click, **Close and keep closed**. A window closed with its own cross counts as a crash and opens again if auto-restart is on.
- Some games forbid macros. Use them in your own game.

## Build it yourself

Altmate is written in Rust and is built on Linux, for example in WSL. You need a recent stable Rust and the `mingw-w64` package.

```bash
rustup target add x86_64-pc-windows-gnu
cargo test -p rbx-core
cargo build --release --target x86_64-pc-windows-gnu -p altmate
```

| Folder | What is inside |
| --- | --- |
| `core` | the rules of the app, without Windows, with tests |
| `ui` | the window, in the [Slint](https://slint.dev) language |
| `app` | work with Windows and Roblox |
| `lang` | translations |

To publish a version, set it in `Cargo.toml`, describe it in `CHANGELOG.md` and press **Run workflow** in **Actions**, **Release**. GitHub builds and publishes it.

**Translations** are plain files, `lang/<code>/LC_MESSAGES/rbx-ui.po`, which open in [Poedit](https://poedit.net) or any text editor. Corrections are welcome. For a new language copy an existing file, translate it and add one line to the list in `core/src/lang.rs`.

## License

© 2026 Kwandy. [MIT with the Commons Clause](LICENSE): use, change and share Altmate for free, but do not sell it.

Licenses of the libraries inside are in [docs/LICENSES.txt](docs/LICENSES.txt).
