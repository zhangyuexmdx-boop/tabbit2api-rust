# Tabbit2API Rust

[简体中文](README.md) | English

Tabbit2API Rust is a local gateway that wraps the Tabbit client installed on your computer and exposes local endpoints compatible with OpenAI Responses, Chat Completions, Assistants, Realtime text, and Anthropic Messages for tools such as Codex, Claude Code, OpenClaw, and Hermes Agent.

It runs on your own machine, relies on the local Tabbit login state, and is intended as a single-user local automation bridge rather than a publicly hosted service.

The gateway runs behind a Rust front door: `rust/app` listens on `127.0.0.1:50124` and answers authentication, attachment validation, non-streaming shaping, and `/v1/models` itself. The Tabbit session, login, attachment upload, and streaming paths that are not ported yet are served by the Node gateway in the same repository on a loopback port. `start.cmd` starts this pair.

## Architecture

| Layer | Owns | Notes |
| --- | --- | --- |
| Rust front door `rust/app` | Port 50124, authentication, attachment validation, `/v1/models`, non-streaming shaping | Starts the original Node gateway on a random loopback port; binds loopback only |
| Node gateway `src/` | Tabbit session, login, attachment upload, streaming SSE | Serves the unported parts through `/__rust/session` and `/__rust/raw-models` |
| Recorded replay `rust/app-cases` | 151 HTTP cases | 151/151 pass today; 6.0% of cases are answered by the original |

The front door keeps the Node child's stdin as a pipe: when the front door exits or is killed, the pipe closes and Node exits with its parent, leaving no background browser or recording process. Loopback requests between Rust and Node use a connection pool and no TLS.

Attachments on non-streaming requests are validated in Rust first: more than 5 files, a file over 20 MiB, or malformed data returns 400 directly instead of reaching the session layer and surfacing as a 502.

Long thinking sessions get a 10-minute internal read timeout, and when Tabbit's UI offers "task mode / direct answer" the bridge picks direct answer, so an external agent harness keeps its own tool loop.

The release build uses `opt-level=3`, fat LTO, `codegen-units=1`, symbol stripping, and mimalloc; on this Windows machine the front door binary shrank from 6.25 MiB to 5.85 MiB, and a cold start answers `/health` with 200 in about 1.4 seconds.

Read together, these numbers make the port's progress concrete: all 151 recorded HTTP cases pass, only 6.0% are still answered by the original Node gateway, and the rest are answered by the Rust front door; the binary is about 0.4 MiB smaller than before the rename, and a cold start serves requests in about 1.4 seconds. The direct channel keeps text-request latency at roughly 4-7 seconds (lower than web automation) with incremental streaming, and room reuse sidesteps the ~20,500-character single-message limit - measured rooms stay reliable up to roughly 266k-281k characters.

## Quick start

Install dependencies once:

```powershell
.\install.cmd
```

Start in the background (Rust front door, no window):

```powershell
.\start.cmd
```

Stop the gateway and its runtime browser:

```powershell
.\stop.cmd
```

Run the original Node gateway in the foreground (rollback or debugging):

```powershell
.\start-bg.node.ps1
```

If no usable runtime profile exists yet, the gateway opens the Tabbit login window first and starts after you finish signing in.

## First login and profile refresh

Tabbit2API Rust uses an independent local runtime profile and does not take over an already running Tabbit window. Recommended flow:

1. Open the official Tabbit client and confirm that web chat works
2. Close all Tabbit windows
3. Run `node src\cli.js login --refresh`
4. Complete sign-in in the Tabbit2API login window that opens
5. Run `start.cmd`

If the runtime has already navigated to the Tabbit login page, or an endpoint explicitly reports that the login state is unavailable, close Tabbit and run `node src\cli.js login --refresh` again. If a model returns `[492]` while you are signed in, `tabbit/priority` continues trying other available models in the current catalog and ultimately falls back to `tabbit/Default`.

## Verify the environment

Check local paths and gateway health:

```powershell
node src\cli.js doctor
```

Start the gateway in the background (Rust front door):

```powershell
.\start.cmd
```

Health check:

```powershell
curl.exe http://127.0.0.1:50124/health
```

List models with the local placeholder API key:

```powershell
curl.exe -H "Authorization: Bearer sk-tabbit-local" http://127.0.0.1:50124/v1/models
```

## Supported platforms

- Windows: officially supported
- macOS: officially supported
- Linux: supported only with manual `TABBIT_EXECUTABLE` and `TABBIT_USER_DATA_DIR` overrides

Default paths:

```text
Windows executable: %USERPROFILE%\AppData\Local\Tabbit\Application\Tabbit.exe or Tabbit Browser.exe
Windows user data directory: %USERPROFILE%\AppData\Local\Tabbit\User Data
macOS executable: /Applications/Tabbit.app/Contents/MacOS/Tabbit
macOS user data directory: ~/Library/Application Support/Tabbit/User Data
```

On Windows, `TABBIT_EXECUTABLE` takes precedence. If it points to a renamed `Tabbit.exe` or `Tabbit Browser.exe`, the other filename in the same directory is tried automatically. When the variable is not set, Windows `App Paths` registry entries are also checked, so custom installations on drives such as D: usually need no manual configuration. If discovery still fails, set the variables explicitly:

```powershell
$env:TABBIT_EXECUTABLE = "D:\Program Files\Tabbit\Application\Tabbit Browser.exe"
$env:TABBIT_USER_DATA_DIR = "$env:LOCALAPPDATA\Tabbit\User Data"
node src\cli.js doctor
```

Default runtime state directories:

```text
Windows runtime directory: %LOCALAPPDATA%\tabbit2api
macOS runtime directory: ~/Library/Application Support/tabbit2api
Linux runtime directory: ~/.local/share/tabbit2api
```

## Common commands

```powershell
.\start.cmd
.\stop.cmd
node src\cli.js login --refresh
node src\cli.js probe
node src\cli.js doctor
```

## Documentation

- [API Reference](docs/api.en.md)
- [Client Integrations](docs/integrations.en.md)
- [Example Configuration](examples/README.en.md)
- [Contributing](CONTRIBUTING.en.md)
- [AI/Maintainer Guide](AGENTS.en.md)

## Usage limitations

- This is not the official Tabbit API.
- It depends on the local Tabbit desktop installation and login state.
- It is intended for local use and should not be exposed directly to the public internet.

## License

GPL-3.0-only. See [LICENSE](LICENSE) for details.
