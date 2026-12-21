# TunnelDesk

Windows uses the [native Rust + CPUI client](docs/cpui.md) by default from v0.2.0. [Download an x64 or ARM64 installer or portable ZIP](https://github.com/NeoZineMind/tunneldesk/releases/latest). Existing Windows users can upgrade through the Tauri updater and keep their profiles, host keys and system credentials. Linux and macOS continue to use Tauri.

TunnelDesk is a Windows/Linux/macOS desktop SSH tunnel manager for development services. It lets local applications keep using real service domains and ports, while TunnelDesk maps selected domains to loopback addresses and forwards traffic through one or more SSH jump hosts.

中文文档请见 [README.zh-CN.md](README.zh-CN.md).

## Overview

Development teams often need to reach databases, caches, internal APIs, or other private services through a jump host. The usual options are either manual SSH commands per service or a global VPN/proxy that changes too much of the workstation.

TunnelDesk takes a narrower approach:

1. You define one or more SSH tunnel configurations.
2. You create service profiles for the domains and ports your apps already use.
3. Each service chooses which tunnel it should use.
4. Starting a profile writes a controlled hosts block and starts the required local listeners.
5. Applications continue connecting to their original service hostnames. By default, the local port follows the remote port.

To use a different port on this machine, set the optional local port when adding or editing a service. For example, set the domain to `es.internal`, the remote port to `9200` and the local port to `19200`. Save and start the profile. Your application connects to `es.internal:19200` and TunnelDesk forwards to `es.internal:9200` over SSH. Clear the local port to follow the remote port again.

- Paste `es.internal:9200` into the domain field to fill both remote fields and keep any local port override.
- Choose automatic allocation beside the local port to skip ports already configured on that IP or currently unavailable. The probe releases the port immediately. Startup checks it again.
- To duplicate a service, open the row's actions menu, choose **复制为新服务**, confirm the suggested port, then add and save the new service. New IDs are independent of display names, including Chinese names. Renaming a service keeps its ID.
- Services sharing a domain in a profile must share a local IP. Each local IP and port combination must be unique. A temporary OS conflict allows saving, but you must free the port or choose another one before starting.

TunnelDesk does not enable TUN mode and does not change Clash, Mihomo, system proxy, browser proxy, WinHTTP, or VPN settings.

## Features

- Multi-tunnel configuration: different services in the same profile can use different SSH jump hosts.
- Profile-based service mappings: create, rename, delete, switch, import, and export service groups by project, environment, or team workflow.
- Service grouping and ordering: organize services into editable groups and keep a stable display/startup order per profile.
- Controlled hosts management: TunnelDesk writes only inside its own `# BEGIN TUNNELDESK` marker block.
- Local loopback listeners: service domains resolve to addresses such as `127.77.0.10`, then TunnelDesk forwards traffic over SSH `direct-tcpip`.
- Tunnel-scoped password storage: passwords are stored in the platform keyring and are never written to JSON settings files.
- Theme modes: `System`, `Light`, and `Dark`, with `System` as the default.
- Startup behavior:
  - `launchAtLogin` opens TunnelDesk when the user logs in.
  - `autoStartProfile` starts the current profile after TunnelDesk launches.
- Backend-side validation for tunnel ids, service ids, ports, loopback addresses, duplicated listeners, and missing tunnel references.
- Startup conflict details with listener addresses and available process names/PIDs; skip unavailable services or require all services to start in strict mode.
- Persistent partial-start reports and incremental retries that reuse SSH sessions and keep hosts mappings aligned with started domain groups.
- CI checks for frontend type safety, production frontend build, Rust formatting, Clippy, and Rust tests.
- CI packaging for Windows x64/ARM64, Linux x64/x86, and macOS x64/ARM64.

## Platform Support

| Platform      | Development     | CI Packages                                     | Notes                                                                                         |
| ------------- | --------------- | ----------------------------------------------- | --------------------------------------------------------------------------------------------- |
| Windows x64   | Supported       | portable `.zip` + NSIS installer                | Primary Windows target                                                                        |
| Windows ARM64 | Supported in CI | portable `.zip` + NSIS installer                | ARM64 target                                                                                  |
| Linux x64     | Supported       | portable `.tar.gz` + `.deb` + `.rpm` + AppImage | Primary Linux target                                                                          |
| Linux x86     | Experimental    | binary + `.deb`                                 | Built without the tray icon because Ubuntu 22.04 does not ship i386 AppIndicator dev packages |
| macOS x64     | Supported in CI | portable `.tar.gz` + unsigned `.dmg`            | Intel target                                                                                  |
| macOS ARM64   | Supported in CI | portable `.tar.gz` + unsigned `.dmg`            | Apple Silicon target                                                                          |

Hosts file changes require elevated privileges:

- Windows: `C:\Windows\System32\drivers\etc\hosts`
- Linux: `/etc/hosts`
- macOS: `/etc/hosts`

Windows release executables request administrator privileges before opening through the system UAC dialog. Approve the request to let TunnelDesk manage hosts; cancelling leaves the application closed. Windows launch at login uses an elevated interactive scheduled task for the current user, configured when you enable the option. Existing Run registry entries are migrated after you first open the upgraded app. Development builds keep the default permission level.

On Linux and macOS, normal configuration editing does not require elevation. On Debian/Ubuntu, the recommended `.deb` package keeps the GUI running as the normal user and uses polkit to authorize a small helper only when TunnelDesk needs to update `/etc/hosts`.

### Ubuntu Usage

Use the `.deb` package when possible. It installs:

- `/usr/lib/tunneldesk/tunneldesk-hosts-helper`
- `/usr/share/polkit-1/actions/com.tunneldesk.hosts.policy`

After installation, open TunnelDesk from the app launcher. When you click Start or Repair hosts, the system authorization dialog appears and only the helper updates the `# BEGIN TUNNELDESK` hosts block. Avoid running the GUI with `sudo TunnelDesk` for regular use because that stores configuration and credentials under `/root/.local/share/TunnelDesk`.

The AppImage remains useful as a portable build, but it does not install the system polkit helper. Prefer a native `.deb` or `.rpm` package when hosts modification is required.

### RPM-based Linux Usage

Use the `.rpm` package on RPM-based distributions such as Fedora, RHEL, and openSUSE. It installs the same helper and polkit policy:

- `/usr/lib/tunneldesk/tunneldesk-hosts-helper`
- `/usr/share/polkit-1/actions/com.tunneldesk.hosts.policy`

After installation, run TunnelDesk as a normal user and authorize hosts changes through the system polkit prompt.

## How It Works

```text
Application -> real.service.domain:port
            -> hosts maps domain to 127.77.x.x
            -> TunnelDesk listens on 127.77.x.x:port
            -> SSH direct-tcpip through the selected jump host
            -> real.service.domain:port from the jump host network
```

A profile can contain multiple enabled services. Each service has its own `tunnelId`. When the current profile starts, TunnelDesk groups enabled services by `tunnelId`, starts one SSH runtime per required tunnel, and creates local listeners for those services.

Only one profile is intended to run at a time. This keeps the hosts marker block deterministic and avoids conflicting local listener ownership.

### Windows Socket Error 10013

On some Windows machines, starting a profile can fail before SSH forwarding begins with `os error 10013` / `WSAEACCES`. TunnelDesk is trying to bind the configured local listener, for example `127.77.0.10:3306`, and Windows denied that socket.

The most common cause is that the TCP port is in an excluded or reserved range created by Hyper-V, WSL, Docker, VPN software, Internet Connection Sharing, or endpoint security. Check the affected port in an elevated PowerShell window:

```powershell
netsh interface ipv4 show excludedportrange protocol=tcp
netstat -ano | findstr :3306
```

If the port is in an excluded range, running TunnelDesk as Administrator usually does not bypass it. Choose a local port outside the excluded range and use it in your application. The remote service can keep its original port.

## Configuration Files

Runtime data is stored in the current user's data directory:

- Windows: `%APPDATA%\TunnelDesk`
- Linux: `$XDG_DATA_HOME/TunnelDesk` or `~/.local/share/TunnelDesk`
- macOS: `~/Library/Application Support/TunnelDesk`

Files created there include:

- `settings.json`: selected profile, selected tunnel, tunnel metadata, SSH endpoint metadata, theme mode, and non-secret behavior settings.
- `profiles.json`: service profiles, service groups/order, loopback mappings, selected tunnel ids, and enabled states.
- `logs\`: rolling application logs.
- `backups\`: hosts backups created when the app can write hosts directly, plus local `profiles.json` backups created before Profile imports. On Linux, the polkit helper stores hosts backups under `/var/lib/tunneldesk/backups`.

Logs default to the `info` filter, which still records `warn` and `error` events. For more verbose troubleshooting, start TunnelDesk with `RUST_LOG=tunneldesk=debug,info`.

Example service profiles live in [examples/service-profiles.example.json](examples/service-profiles.example.json). Real team profiles should be distributed out-of-band or imported through the UI, not committed with production hostnames.

Profiles can be created, renamed, deleted, switched, imported, and exported from the Services page. Profile switching and profile mutations are disabled while a profile is running so the hosts block and active listeners cannot drift from the selected configuration.

Service Profile import/export is intentionally limited to `profiles.json` data: Profile names, service mappings, loopback addresses, selected `tunnelId` values, and enabled states. It does not include SSH tunnel metadata, app behavior settings, identity file paths, or password values. After importing a team Profile, each workstation still needs matching local tunnel configurations for the referenced `tunnelId` values.

## Security Model

TunnelDesk follows the same high-level split used by desktop SSH managers such as Xshell and SecureCRT: connection/session metadata is stored as normal configuration, while secret values live in the operating-system credential store.

The important boundaries are:

- SSH passwords are never written to `settings.json`, `profiles.json`, logs, or exported profile metadata.
- The frontend can save, delete, or check whether a tunnel password exists, but it cannot read a saved password back.
- The frontend cannot choose arbitrary credential keys.
- The Rust backend derives stable tunnel password keys using:

```text
TunnelDesk:tunnel:{tunnelId}:password
```

- Saved password values are protected by the platform keyring under the current OS user account boundary.
- Deleting a tunnel password removes the keyring entry for that tunnel id.
- Hosts writes are scoped to the TunnelDesk marker block only.

This model reduces accidental disclosure through JSON files, UI state, logs, screenshots, and profile exports. It is still not a replacement for securing the OS account, disk encryption, backups, malware boundary, and workstation access.

### SSH host verification and login

After upgrading to v0.1.24, open **隧道 → 核对指纹** or test each SSH endpoint manually. Check the displayed SHA256 fingerprint with the administrator over an independent channel before accepting. TunnelDesk stores pins per host and port on this computer. Startup without user interaction skips authentication for unknown hosts. A changed fingerprint blocks login and reconnects. After verifying a planned key rotation, stop the profile and use **核对指纹** to replace the saved pin.

Choose password, a local private key, or OpenSSH Agent. A private key passphrase is optional and stored in a separate system keyring entry. For Agent login, start the system OpenSSH Agent and load your key first.

### Service management and health

The service table separates local and remote endpoints. Star a service to pin it within its group on this computer. Filter by port, tunnel or status, expand or collapse groups, and right-click a row for shortcuts. Batch group and tunnel changes stay in the draft until **保存配置**.

Running services receive a TCP connection check through SSH every minute by default, with extra checks on network recovery or wake. These probes open a remote TCP connection without sending application data. They verify reachability only. See **诊断** for latency, last check time, active connections, uploads and downloads. In **设置 → 服务健康检查**, adjust or disable periodic checks and control the one-time alert after three consecutive failures. A successful check resets the count. On Windows use the installed build for desktop notifications.

## Startup Behavior

TunnelDesk has two separate startup-related settings:

- `launchAtLogin`: registers the app with the operating system so TunnelDesk opens after login.
- `autoStartProfile`: starts the currently selected profile after the app has launched.

On Windows, `launchAtLogin` registers a scheduled task for the current user. On Linux, it writes a desktop autostart entry under `~/.config/autostart/TunnelDesk.desktop`. On macOS, it writes a user LaunchAgent plist under `~/Library/LaunchAgents/com.tunneldesk.app.plist`.

Use both settings together if you want the app to open after login and immediately start the active development profile.

## Development

The Windows client needs Rust stable, the Windows SDK and Visual Studio Build Tools with the C++ desktop workload. Packaging also requires PowerShell 7 and NSIS 3.

```powershell
cargo run --locked --manifest-path src-tauri/Cargo.toml
.\scripts\package-cpui.ps1 -Architecture x64
```

For Tauri development, use Node.js 24 and the pnpm version pinned in package.json. Running the Tauri client on Windows also requires WebView2.

```powershell
pnpm install --frozen-lockfile
pnpm tauri:dev
```

Frontend checks:

```powershell
pnpm typecheck
pnpm build
```

Rust checks:

```powershell
cd src-tauri
cargo fmt --all -- --check
cargo test
cargo clippy --all-targets -- -D warnings
```

Build a local Tauri package:

```powershell
pnpm tauri:build
```

Build Linux `.deb`, `.rpm`, and AppImage packages:

```bash
pnpm tauri:build:linux
```

## CI and Packaging

The GitHub Actions workflow in [.github/workflows/ci.yml](.github/workflows/ci.yml) runs:

- Frontend job on `windows-latest`:
  - `pnpm install --frozen-lockfile`
  - `pnpm typecheck`
  - `pnpm build`
- Rust job on `windows-latest`:
  - `cargo fmt --all -- --check`
  - `cargo clippy --all-targets -- -D warnings`
  - `cargo test`
- The [release workflow](.github/workflows/release.yml) builds packages on version tags.
  - Windows x64: `x86_64-pc-windows-msvc`, portable executable `.zip` and NSIS installer are separate artifacts.
  - Windows ARM64: `aarch64-pc-windows-msvc`, portable executable `.zip` and NSIS installer are separate artifacts.
  - Linux x64: `x86_64-unknown-linux-gnu`, portable binary `.tar.gz`, `.deb`, `.rpm`, and AppImage.
  - Linux x86: `i686-unknown-linux-gnu`, release binary + `.deb`, marked experimental and built without the tray icon.
  - macOS x64: `x86_64-apple-darwin`, portable binary `.tar.gz` and unsigned `.dmg`.
  - macOS ARM64: `aarch64-apple-darwin`, portable binary `.tar.gz` and unsigned `.dmg`.
- Publishing verifies the Windows installer and update metadata signatures and generates `latest.json`, per-architecture CPUI feeds and `SHA256SUMS.txt`.

The package workflow is based on the Tauri 2 GitHub Actions distribution approach: [Tauri GitHub pipelines](https://v2.tauri.app/distribute/pipelines/github).

## Data Model

Current settings use schema version 2:

- `AppSettings.tunnels`: all tunnel configurations.
- `AppSettings.currentTunnelId`: the tunnel selected in the tunnel management UI.
- `AppSettings.behavior.themeMode`: `system`, `light`, or `dark`.
- `ServiceConfig.tunnelId`: the tunnel used by a service.

Older settings with a single SSH configuration are migrated to a default tunnel. Older service profiles are migrated so services reference the default tunnel.

## Known Limits and Roadmap

- Only one active profile is supported at a time.
- Linux x86 packaging is marked experimental in CI and disables the tray icon to avoid unavailable i386 AppIndicator packages on Ubuntu 22.04.
- macOS packages are unsigned and not notarized.
- More import/export and team-sharing workflows can be added once the core local model settles.

## Documentation

- [Architecture](docs/architecture.md)
- [Configuration](docs/configuration.md)
- [Example service profiles](examples/service-profiles.example.json)
