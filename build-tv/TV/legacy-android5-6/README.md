# Android 5.0 / 5.1 / 6.0 兼容包（minSdk 21）

本目录只存放让工程可以编译到 `minSdk 21` 所需的**覆盖文件**，使用时复制回工程对应路径（覆盖 `TV/` 主工程），再执行 `./gradlew :app:assembleRelease`。

## 覆盖文件清单

| 本目录路径 | 说明 |
| --- | --- |
| `gradle/libs.versions.toml` | `minSdk` 改为 21；appcompat 1.7.0、material 1.12.0、lifecycle 2.8.7、room 2.7.2、glide 4.16.0 |
| `app/build.gradle` | 版本号 `5.8.8-smart15-legacy8` / `versionCode 602`；`splits.abi` 只保留 `armeabi-v7a`，只出电视端 32 位包 |
| `app/libs/tvbus-release.aar` | 重打包，`minSdkVersion` 由 24 改为 21 |
| `app/libs/hook-release.aar` | 同上 |
| `quickjs/libs/runtime-release.aar` | 同上 |
| `app/src/{mobile,leanback}/res/layout/dialog_module.xml`、`item_module.xml` | 去掉 material 1.14 才有的 `Widget.Material3Expressive.*.Wavy` 样式与 `app:wavelength` 属性，改用 `Widget.Material3.CircularProgressIndicator` |
| `app/src/main/java/com/fongmi/android/tv/utils/ModuleUtil.java` | 移除 `setWaveSpeed` |
| `app/src/main/java/com/fongmi/android/tv/ui/dialog/ModuleDialog.java` | 移除 `setWaveSpeed` |
| `app/src/leanback/java/com/fongmi/android/tv/ui/activity/ModuleActivity.java` | 移除 `setWaveSpeed` |
| `app/src/mobile/java/com/fongmi/android/tv/ui/fragment/ModuleFragment.java` | 移除 `setWaveSpeed` |
| `app/src/main/java/com/fongmi/android/tv/App.java`、`ui/activity/RestartActivity.java` | `getSystemService(ActivityManager.class)` 在 API 22 及以下不存在，改为字符串方式获取，修复 Android 5.1 能安装但无法启动 |
| `app/src/main/java/com/fongmi/android/tv/player/PlaybackLog.java`、`ui/dialog/PlaybackButtonsPanel.java`、`utils/RuntimeInstaller.java`、`service/UpdateService.java` | 同类 `getSystemService(Class)` 调用改为字符串方式，避免 5.x 运行期崩溃 |

## 说明

- 该包覆盖 Android 5.0 / 5.1 / 6.0，同样适用于 Android 7+，但 7+ 建议用主工程构建的 `apk/android7-plus` 版本。
- 兼容版只编译电视端 32 位：`./gradlew :app:assembleLeanbackRelease`，产物为 `leanback-armeabi_v7a.apk`。
- Android 4.4（API 19/20）无法支持：播放内核 Media3 最低 API 21。
- 两个版本同包名同签名，可互相覆盖安装，同机只能装一个。
