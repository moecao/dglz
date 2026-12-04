# 四叶草TV 8 项优化

- [x] 1. 封面秒级显示：缩略图协商（?w=480）+ 后台 enrich_covers_fast/bg + LRU 缓存修复
- [x] 2. 多源管理显示"已缓存"标记（验证通过：ipc_sources_list + renderTvboxSourcesList）
- [x] 3. 滚动 bug 修复：bindAutoLoadMore 重写（debounce + MutationObserver 自动续页）
- [x] 4. 演员头像 + 演员作品封面：ipc_actor_works fast+bg，毫秒级返回带封面
- [x] 5. 点击影片预聚合网盘：pan:search 每次聚合写 PAN_CACHE；点击即后台预聚合
- [x] 6. 设置里预加速/封面预合开关：settings-prefetch-toggle / settings-cover-warm-toggle
- [x] 7. 预加载页面毫秒级：封面预合开启时卡片入队 coverQueue 后台预匹配
- [x] 8. 每影片有封面（后台补齐+占位图兜底）、每演员有头像（douban avatar）、预览图由豆瓣详情补齐
