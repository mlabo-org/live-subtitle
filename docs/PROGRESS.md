# Live Subtitle — Progress Checklist

Active spec: [SPEC.md](SPEC.md)

## Phase 1: Core Discovery & Settings
- [x] Add `builtin_model_dirs: Vec<PathBuf>` to `TranslateSettings` in `src/translate.rs` and plumb it to `builtin::translate` / `builtin::warm_up`. (2026-12-16, `cargo test` 28/28 pass)
- [x] Extend `src/builtin.rs` to scan `extra_dirs` for both `discover` and `recommended_model`, skip `mmproj` (case-insensitive) / non-GGUF / secondary split shards, label concisely, and deduplicate by canonical path. (2026-12-16, `cargo test` 28/28 pass)
- [x] Add unit tests in `src/builtin.rs` for multi-folder discovery, filtering, deduplication, and recommended-model lookup. (2026-12-16, `user_added_folders_are_scanned_recursively_filtered_and_deduplicated` pass)

## Phase 2: GUI, llama.cpp Bump & Bilingual Docs
- [x] Update `src/main.rs`: add multi-folder management UI in Built-in settings (list, add via native picker, remove, auto-rescan) and upgrade top-bar Built-in model display to a `ComboBox`. (2026-12-16, compiled & verified in release bundle)
- [x] Bump `scripts/llama-server.sh` to `llama.cpp b13358` (`08c00f2becc85024ef5cb4d705e402bf9a65b0a0`) for full `qwen4` + `qwen4exp` support (requested by user). (2026-12-16, built `1.1.1-dev commit 08c00f2`, `otool -L` system frameworks only)
- [x] Update `README.md` and `README.ja.md` in sync (custom model folders + `llama.cpp b13358` verified version). (2026-12-16)

## Phase 3: Verification, Build & Install
- [x] Run unit tests in a temporary `CARGO_TARGET_DIR` and confirm all pass. (2026-12-16, 28 passed, 0 failed)
- [x] Run `AGENTS.md` real-server verification (`real_server`) with `b13358` and `gemma-4-26B_q4_0-it.gguf`. (2026-12-16, `the_real_server_translates_stops_and_orphans_are_reaped` ok in 13.23s; `real_host` skipped as download code was unchanged)
- [x] Verify live `b13358` `llama-server` load + Japanese translation with `qwen4-35b-a3b-q4_K_M.gguf` using Live Subtitle's exact launch flags. (2026-12-16, loaded in 16.63s, translated in 0.40s / 52.12 t/s, `reasoning=None`)
- [x] Stop running `Live Subtitle.app` cleanly via AppleScript, build & install signed `~/Applications/Live Subtitle.app` with the local signing identity, verify code signature and launch, and confirm no `target/` exists in repo. (2026-12-16, `codesign --verify --strict --deep` pass, certificate requirement preserved, running, `NO_REPO_TARGET=OK`)
- [x] Phase 4 (UI responsibility separation + manual path input & candidate folder suggestions per user feedback): remove duplicate model picker & single-file GGUF button from Settings, put Model folders at top of Built-in settings with manual path entry (`~` expansion) + native picker + one-click suggested folder chips (auto-detected non-TCC GGUF folders + common generic dirs), keep model selection solely in top-bar pulldown with compact closed label, sync READMEs, retest, rebuild & reinstall. (2026-12-16, `cargo test` 30 passed / 0 failed, `codesign --verify --strict --deep` pass, running, `NO_REPO_TARGET=OK`)
