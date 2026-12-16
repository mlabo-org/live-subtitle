# Live Subtitle — Configurable Built-in Model Folders Spec

## Goal

Enable the built-in `llama.cpp` translation engine (`Engine::Builtin`) to discover and select GGUF models from arbitrary user-configured folders (multiple folders supported), without coupling Live Subtitle to any external app name and while keeping the Ollama backend intact for public users.

## Principles & Constraints

- **Public-repo neutrality**: Never hardcode user-specific or third-party app paths in source code or defaults.
- **Keep Ollama intact**: Preserve `Engine::Ollama`, model discovery, and memory-release behavior unchanged.
- **Read-only external access**: User-configured model folders are strictly read-only; Live Subtitle never modifies, moves, or deletes files inside them.
- **Backward-compatible settings**: Existing `app.ron` (`live-subtitle.settings.v1`) must load cleanly with `builtin_model_dirs` defaulting to empty.
- **Managed files untouched**: Do not edit `src/app_shell_foundation.rs` or `.app-shell-foundation/`.
- **Bilingual docs parity**: Keep `README.md` and `README.ja.md` in sync, and keep all repo paths relative.
- **Code signing & build**: Build and install via `CODESIGN_IDENTITY="<signing identity>" scripts/bundle.sh` (temporary target directory; no `target/` left in the repo).

## Scope & Out of Scope

### In Scope
- `src/translate.rs`: Add persisted `builtin_model_dirs: Vec<PathBuf>` to `TranslateSettings` (`#[serde(default)]`) and pass it to `builtin::translate` / `builtin::warm_up`.
- `src/builtin.rs`:
  - Include `extra_dirs` in both `discover(extra_dirs)` and `recommended_model(extra_dirs)` (`find_model_file`).
  - Recursively scan each extra folder (up to `FOLDER_DEPTH`), excluding files `< 1 GB`, non-GGUF files (`GGUF` magic check), `mmproj` projectors (case-insensitive), and secondary split GGUF shards (`-00002-of-*`, etc.).
  - Label models from extra folders using a concise, disambiguated folder label (without hardcoding app names) and deduplicate across all stores by canonical path.
  - Provide `suggest_dirs(existing)` to scan non-TCC locations (`~/Library/Application Support`, `~/Models`, `~/models`, `~/LLMs`) in the background for folders holding valid GGUF models (>= 1 GB) and aggregate them as one-click candidate folders without hardcoding any third-party app name, plus `expand_tilde(raw)` for manual path entry.
  - Unit tests covering multiple custom folders, nested subdirectories, `mmproj` and secondary split shard exclusion, deduplication, recommended-model lookup in custom folders, candidate folder discovery, and tilde expansion.
- `src/main.rs`:
  - Settings UI under Built-in engine: focus solely on model folder management (registered list with Remove, manual path input with `~` expansion, native multi-folder picker, one-click candidate chips for auto-detected GGUF folders and common generic locations `~/Models`, `~/Documents/Models`, `~/Downloads`) plus `Refresh models` and `Free memory` (no duplicate model picker or single-file GGUF picker in Settings).
  - Top-bar `Engine::Builtin` picker: sole model selection `ComboBox` listing the recommended model and all discovered GGUF models from default stores and user-added folders (compact filename on the closed button, full source/size in the open list).
  - Ensure `builtin_model_dirs` edits sync `SharedSettings` and rescan without unnecessarily restarting a running `llama-server`.
- `scripts/llama-server.sh`: Bump pinned `llama.cpp` release from `b12503` to `b13358` (`08c00f2becc85024ef5cb4d705e402bf9a65b0a0`) so full `qwen4` + `qwen4exp` architecture support is bundled.
- `README.md` & `README.ja.md`: Document configurable custom model folders, top-bar Built-in model switching, and updated `llama.cpp` version after real-server verification.
- Build, sign, install `~/Applications/Live Subtitle.app`, and verify launch.

### Out of Scope
- Removing or altering Ollama / Claude / Codex backends.
- Changing ASR (whisper.cpp), VAD (Silero), AGC, or caption band behavior.

## Verification Criteria

1. Unit tests (`CARGO_TARGET_DIR=<tmp> cargo test`) pass, including new tests for multi-folder GGUF discovery, split-shard/mmproj filtering, deduplication, and recommended-model lookup in custom folders.
2. `AGENTS.md` llama.cpp upgrade check: run `LIVE_SUBTITLE_LLAMA_SERVER=<path> CARGO_TARGET_DIR=<tmp> cargo test --release -- --ignored --test-threads=1 real_` against `gemma-4-26B_q4_0-it.gguf` with `b13358`.
3. Live Qwen4 check: bundled `b13358` `llama-server` loads `qwen4-35b-a3b-q4_K_M.gguf` with Live Subtitle's exact CLI flags and returns a clean single-line Japanese subtitle translation via `/v1/chat/completions`, then stops cleanly.
4. Signed bundle check: `CODESIGN_IDENTITY="<signing identity>" scripts/bundle.sh` succeeds, `codesign --verify --strict --deep` and `codesign -d -r-` confirm the stable certificate requirement, and `Live Subtitle.app` launches cleanly with no `target/` left in the repo.
