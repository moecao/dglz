# 四叶草TV盒子（FongMi/TV 定制版）

这个app和tvbox类似但又有很大的不同专门解决一些痛点
1.它内置智能配置源自动切换--省去你自己维护的烦恼
2.当播放一部视频当前线路卡的时候会自动切换至其它最快的线路(免去自己手动切换的烦恼)
3.无论播放哪一部影片都全源全线路聚合显示并智能切换至最快的线路
4.永久免费,放心使用.无任何暗门,开源,如觉得好可以打赏一下,老婆要求搞事情得有钱赚

Android TV、手機、平板都能用，支援本地檔案與網址播放。

## 定制版说明

| 版本 | 安装包目录 | 支持系统 | minSdk |
| --- | --- | --- | --- |
| 5.8.8-smart15 | [apk/android7-plus](apk/android7-plus) | Android 7.0 及以上（含 Android 15/16/17） | 24 |
| 5.8.8-smart15-legacy8 | [apk/android5-6](apk/android5-6) | Android 5.0 / 5.1 / 6.0 | 21 |

`apk/android7-plus` 内 4 个包：`leanback`（电视/盒子）与 `mobile`（手机/平板），再按 CPU 分 `arm64-v8a` / `armeabi-v7a`。电视端一般用 `leanback-arm64_v8a.apk`；老盒子用 `leanback-armeabi_v7a.apk`。

`apk/android5-6` 仅提供电视端 32 位包 `leanback-armeabi_v7a.apk`（Android 5/6 的老电视、老盒子基本都是 32 位 ARM）。

- 包名 `com.fongmi.android.tv`，签名一致（CN=TV），两个版本可互相覆盖安装，同机只能装一个。
- **Android 4.4（API 19/20）不支持**：播放内核为 AndroidX Media3，官方最低要求 API 21，不是改 minSdk 能绕过。

### 本定制版改动

1. 跨源搜索聚合：同名影视合并为一条结果，并按响应速度排序。
2. 全源线路池：进入详情后把所有搜索源的线路汇总成一个线路列表，自动选最快线路，播放失败按线路逐级降级，并保留当前集数。
3. 内置源配置开机自动更新（永久生效）。
4. 直播源替换与直播播放修复。
5. 修复搜索崩溃（正则 `(?U)` 兼容问题）、改名「四叶草TV盒子」并替换 logo。
6. 修复搜索点击崩溃：`TransactionTooLargeException`（60 个源直接塞 Intent 超 1MB），改为进程内缓存 + token 传递。
7. 首页默认源改为国内可直连、封面可正常加载的源（优先非凡/量子等 https 源），用户手动切换仍会保存并优先使用。
8. 首页「更新推荐」点击进入后，后台按片名聚合全部源的线路，与搜索结果一致地自动优选切换。
9. 播放卡顿自动切线：累计 1~2 次明显缓冲（单次 ≥5 秒）即切到更快线路；切换顺序按源速度最快依次选择，不再按列表从左到右。
10. 修复搜索结果尚未加载完时点击进入的空指针崩溃（`History` 未初始化）。
11. 修复 TCL Android 5.1 能安装但无法启动的问题：API 22 及以下不支持 `getSystemService(Class)`。
12. 修复 TCL Android 5.1 启动后立即崩溃：`Html.fromHtml(String, int)` 仅 API 24+，改为版本兼容写法。
13. 分类页与首页推荐点击视频时，自动聚合全部源的线路（跨源片名模糊匹配，含季数归一），线路陆续汇入可切换。
14. 弹幕默认开启：首次安装即自动加载并显示弹幕，内置 B 站弹幕搜索作为默认弹幕源（无需配置接口地址）。
15. 设置新增「成人内容」开关，默认关闭；关闭时按源名/分类关键词隐藏成人源，点击可开启。
16. 修复 TCL Android 5.1 退出播放页返回上级目录时崩溃：`PlaybackService.onDestroy` 调用了 API 24+ 的 `stopForeground(int)`，低版本改为 `stopForeground(true)`。
17. 电视端与手机端设置页新增「打赏作者」，点击可查看收款二维码。
18. 弹幕匹配精准度大幅提升：核心片名不符或集数冲突的候选直接排除，过滤预告/解说/花絮/剪辑等非正片内容；没有可靠匹配时宁可不加载，避免播放错误弹幕。
19. 弹幕字体默认放大到 1.5 倍（原 1.0 倍），可在设置中继续调整。
20. 电视端视频开始播放后自动进入全屏；低版本系统对画中画 API 做了兼容处理，避免异常。
21. 内置配置源增加国内可访问的镜像地址，主源加载失败时自动切换并提示。

### 打赏作者

如果这个版本对你有帮助，欢迎请作者喝一杯奶茶 ☕

<p align="center">
  <img src="docs/donate_qr.png" alt="微信赞赏码" width="280" />
</p>

<p align="center">微信扫码赞赏，感谢支持</p>

### 编译

```bash
export JAVA_HOME=<JDK 21 路径>
./gradlew :app:assembleRelease
```

`local.properties` 含签名口令，未纳入仓库；请自行创建并填写 `sdk.dir`、`storeFile`、`keyAlias`、`storePassword`。

Android 5/6 兼容包需要额外改动，见 [legacy-android5-6/README.md](legacy-android5-6/README.md)。

---

以下为上游原版说明：


[使用指南](https://fongmi.github.io/TV) · [討論群組](https://t.me/fongmi_official)

## 主要功能

- **瀏覽**：分類篩選、跨站搜尋、收藏、播放記錄與無痕模式。
- **播放**：倍速、字幕、彈幕、片段跳過、畫中畫與背景音訊。
- **直播**：分組選台、節目表、頻道收藏與線路切換。
- **操作**：電視遙控器、手機手勢、DLNA 投放與接收。
- **互通**：網頁遙控、檔案傳輸、記錄同步與 Android Auto。

爬蟲開發說明與 Java、Python、QuickJS 範例見 [CatVodSpider](https://github.com/FongMi/CatVodSpider)。

## Star History

<a href="https://www.star-history.com/?repos=FongMi%2FTV&amp;type=date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=FongMi/TV&amp;type=date&amp;theme=dark" />
    <img alt="FongMi/TV Star History" src="https://api.star-history.com/chart?repos=FongMi/TV&amp;type=date" />
  </picture>
</a>
