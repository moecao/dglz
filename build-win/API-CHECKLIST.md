# API-CHECKLIST (2026-11-29 20:20)

Levels: compiled < unit-tested < live-tested (verified in the real `tauri dev` window via CDP).
All 35 channels are implemented and registered. 60 unit tests pass.

| Channel | Module | Level | Notes |
|---|---|---|---|
| state:get / state:set | sync.rs, state.rs | live-tested (state:get, state:set via frontend) | syncToken still plaintext |
| config:load / config:mirrors / sites:list | config.rs | live-tested | only mirror#1 reachable on this network |
| config:pick-file / open:external | main.rs | compiled only | |
| cms:home / cms:list | cms.rs | unit-tested + function-level live | |
| aggregate:home / aggregate:list | aggregate.rs | live-tested | list now falls back to child categories |
| aggregate:quick-home | aggregate.rs | live-tested, FAILS | same as original JS on this network |
| search:all / search:cancel | search.rs | live-tested (search:all) | |
| detail:aggregate | detail.rs | live-tested | 4 lines returned |
| douban:home / douban:list | douban.rs | live-tested | |
| douban:resolve | douban.rs | compiled only | |
| resolve:parse | parse.rs | live-tested | share page -> m3u8 |
| proxy:base + local proxy | proxy.rs | live-tested | token 404, loopback 403, m3u8 rewrite, segment 206 |
| live:load | live.rs | live-tested, FAILS | all live mirrors unreachable here |
| danmaku:fetch | danmaku.rs | unit-tested | no network test |
| sync:* / device:* / remote:* / devices:list | sync.rs | unit-tested (merge logic) | no test account |
| update:check / update:download | update.rs | unit-tested | needs SHA256 from the release |

Not verified anywhere: hls.js actually playing video, danmaku rendering, remote:command events.
