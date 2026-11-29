package com.fongmi.android.tv.api.config;

import android.text.TextUtils;

import com.fongmi.android.tv.App;
import com.fongmi.android.tv.api.BuiltinConfig;
import com.fongmi.android.tv.api.HomeSourceProbe;
import com.fongmi.android.tv.api.loader.BaseLoader;
import com.fongmi.android.tv.api.node.NodeRuntime;
import com.fongmi.android.tv.bean.Config;
import com.fongmi.android.tv.bean.Depot;
import com.fongmi.android.tv.bean.Parse;
import com.fongmi.android.tv.bean.Rule;
import com.fongmi.android.tv.bean.Site;
import com.fongmi.android.tv.event.ConfigEvent;
import com.fongmi.android.tv.setting.Setting;
import com.fongmi.android.tv.event.RefreshEvent;
import com.fongmi.android.tv.impl.Callback;
import com.fongmi.android.tv.utils.UrlUtil;
import com.github.catvod.bean.Doh;
import com.github.catvod.bean.Header;
import com.github.catvod.bean.Proxy;
import com.github.catvod.runtime.NodeRuntimeApi;
import com.github.catvod.utils.Decoder;
import com.github.catvod.utils.Json;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.function.Function;
import java.util.stream.Collectors;

public class VodConfig extends BaseConfig {

    private static final String TAG = VodConfig.class.getSimpleName();
    // 首页预设源优先级：国内可直连且封面可正常加载
    private static final String[] HOME_PREFERRED_NAMES = {"非凡", "量子", "豆瓣", "多多", "暴风", "天空", "百度"};

    private Site home;
    private String wall;
    private Parse parse;
    private List<Doh> doh;
    private List<Rule> rules;
    private List<Site> sites;
    private List<String> ads;
    private List<String> flags;
    private List<Parse> parses;

    public static VodConfig get() {
        return Loader.INSTANCE;
    }

    public static int getCid() {
        return get().getConfig().getId();
    }

    public static String getUrl() {
        return get().getConfig().getUrl();
    }

    public static String getDesc() {
        return get().getConfig().getDesc();
    }

    public static int getHomeIndex() {
        return get().getSites().indexOf(get().getHome());
    }

    public static boolean hasParse() {
        return !get().getParses().isEmpty();
    }

    public static void load(Config config, Callback callback) {
        get().clear().config(config).load(callback);
    }

    public VodConfig init() {
        return config(Config.vod());
    }

    public VodConfig config(Config config) {
        this.config = config;
        return this;
    }

    public VodConfig clear() {
        return clear(false);
    }

    public void destroy() {
        clear(true);
    }

    private VodConfig clear(boolean exiting) {
        ads = null;
        doh = null;
        home = null;
        wall = null;
        parse = null;
        sites = null;
        flags = null;
        rules = null;
        parses = null;
        if (exiting) BaseLoader.get().destroy();
        else BaseLoader.get().clear();
        RuleConfig.get().invalidate();
        return this;
    }

    @Override
    protected String getTag() {
        return TAG;
    }

    @Override
    protected Config defaultConfig() {
        return Config.vod();
    }

    @Override
    protected void cancelLoad() {
        NodeRuntime.get().cancelLoad();
    }

    @Override
    protected void postEvent() {
        super.postEvent();
        ConfigEvent.vod();
        // 自动探测首页源：封面与各版块都有内容才切换
        HomeSourceProbe.schedule();
    }

    @Override
    protected void load(Config config) throws Throwable {
        boolean node = NodeRuntime.isConfig(config.getUrl());
        NodeRuntime runtime = NodeRuntime.get();
        if (!node) runtime.clear();
        NodeRuntimeApi.LoadedConfig loaded = null;
        try {
            if (node) loaded = runtime.loadConfig(config.getUrl());
            String json = node ? loaded.json() : Decoder.getJson(UrlUtil.convert(config.getUrl()), TAG);
            // 统一还原图片伪装 / 带注释等特殊格式，保证校验与缓存都是纯 JSON
            json = BuiltinConfig.normalizeVodBody(json);
            // 先校验再缓存，避免把错误页面、空配置写成内置源缓存
            JsonObject object = validate(json);
            if (BuiltinConfig.isBuiltin(config.getUrl())) BuiltinConfig.cacheVod(json);
            runtime.prune(loaded, Config.getAll(VOD).stream().map(Config::getUrl).toList(), config.getUrl());
            checkJson(config, object, loaded);
        } catch (Throwable e) {
            if (node) runtime.fail(loaded);
            throw e;
        }
    }

    @Override
    protected boolean loadCache() throws Throwable {
        // 老缓存也要补上内置 4K 源，避免升级后必须等下次自动刷新才出现
        String json = BuiltinConfig.withExtraSites(BuiltinConfig.cachedVod());
        if (TextUtils.isEmpty(json)) return false;
        checkJson(getConfig(), validate(json), null);
        return !getSites().isEmpty();
    }

    /**
     * 校验配置内容必须是 JSON 对象且包含非空的 sites 或 urls。
     */
    private JsonObject validate(String json) throws Exception {
        if (!Json.isObj(json)) throw new Exception("Config is not a valid json");
        JsonObject object = Json.parse(json).getAsJsonObject();
        boolean sites = object.has("sites") && !Json.safeListElement(object, "sites").isEmpty();
        boolean urls = object.has("urls") && object.get("urls").isJsonArray() && !object.getAsJsonArray("urls").isEmpty();
        if (!sites && !urls) throw new Exception("Config sites is empty");
        return object;
    }

    @Override
    protected boolean isLoaded() {
        return !getSites().isEmpty();
    }

    private void checkJson(Config config, JsonObject object, NodeRuntimeApi.LoadedConfig loaded) throws Throwable {
        if (object.has("msg")) throw new Exception(object.get("msg").getAsString());
        if (object.has("urls")) {
            List<Depot> items = Depot.arrayFrom(object.getAsJsonArray("urls").toString());
            if (items.isEmpty()) throw new Exception("Depot urls is empty");
            if (loaded != null) NodeRuntime.get().accept(loaded);
            parseDepot(config, items);
            return;
        }
        parseConfig(config, object);
        if (loaded != null) NodeRuntime.get().accept(loaded);
    }

    private void parseDepot(Config config, List<Depot> items) throws Throwable {
        List<Config> configs = new ArrayList<>();
        for (Depot item : items) configs.add(Config.find(item, VOD));
        load(this.config = configs.get(0));
        Config.delete(config.getUrl());
    }

    private void parseConfig(Config config, JsonObject object) {
        initList(object);
        initLive(config, object);
        initWall(config, object);
        initSite(config, object);
        initParse(config, object);
        config.setLogo(Json.safeString(object, "logo"));
        config.setAssrt(Json.safeString(object, "assrt"));
        config.setNotice(Json.safeString(object, "notice"));
        config.setDanmaku(Json.safeString(object, "danmaku"));
    }

    private void initList(JsonObject object) {
        setHeaders(Header.arrayFrom(fetchArray(object, "headers")));
        setProxy(Proxy.arrayFrom(fetchArray(object, "proxy")));
        setRules(Rule.arrayFrom(fetchArray(object, "rules")));
        setDoh(Doh.arrayFrom(fetchArray(object, "doh")));
        setFlags(Json.safeListString(object, "flags"));
        setHosts(Json.safeListString(object, "hosts"));
        setAds(Json.safeListString(object, "ads"));
    }

    private void initLive(Config config, JsonObject object) {
        if (Json.isEmpty(object, "lives")) return;
        Config temp = Config.find(config, LIVE).save();
        boolean sync = LiveConfig.get().needSync(config.getUrl());
        if (sync) LiveConfig.get().config(temp.update()).parse(object);
    }

    private void initWall(Config config, JsonObject object) {
        if (Json.isEmpty(object, "wallpaper")) return;
        this.wall = Json.safeString(object, "wallpaper");
        Config temp = Config.find(wall, config.getName(), WALL).save();
        boolean sync = WallConfig.get().needSync(wall);
        if (sync) WallConfig.get().config(temp.update());
    }

    private void initSite(Config config, JsonObject object) {
        // 统一策略：只保留 CMS 直连接口（type 0/1）。
        // type >= 2 是 spider jar / drpy / 网盘线路：
        //   - Android 5/6 上 quickjs 依赖 CompletableFuture 直接崩溃；
        //   - Android 7+ 虽能启动但依赖扫码登录网盘，偏离开箱即用定位，且会弹登录提示。
        // 过滤放在 parseJar 之前，避免对纯网盘源做一次无意义的 jar 下载与 DexClassLoader 加载。
        List<Site> keepers = Json.safeListElement(object, "sites").stream()
                .map(e -> Site.objectFrom(e, ""))
                .filter(site -> site.getType() <= 1)
                .distinct()
                .collect(Collectors.toCollection(ArrayList::new));
        if (keepers.isEmpty()) {
            // 当前源没有任何本端可用的站点 → 让 BaseConfig 走失败分支：
            //   内置智能源会自动轮换到下一个；
            //   全部内置源都失效时回到 GitHub 自动发现 / 本地缓存。
            throw new IllegalStateException("配置源没有可用的直连接口，已跳过该源");
        }
        String spider = Json.safeString(object, "spider");
        // 只有过滤后真的留下了 spider 类型的站点，才值得去 parseJar；
        // CMS 直连接口不需要 jar，跳过可避免白跑一次下载。
        if (!TextUtils.isEmpty(spider)) {
            boolean needJar = keepers.stream().anyMatch(s -> !TextUtils.isEmpty(s.getJar()));
            if (needJar) BaseLoader.get().parseJar(spider, true);
        }
        keepers.forEach(s -> {
            String jar = Json.safeString(object, "spider");
            if (TextUtils.isEmpty(s.getJar()) && !TextUtils.isEmpty(jar)) s.setJar(jar);
        });
        setSites(keepers);
        Map<String, Site> items = Site.findAll().stream().collect(Collectors.toMap(Site::getKey, Function.identity()));
        getSites().forEach(site -> site.sync(items.get(site.getKey())));
        // 用户手动选择过的首页源优先；否则回退到国内可直连、封面可正常加载的预设源
        Site home = getSites().stream().filter(item -> item.getKey().equals(config.getHome())).findFirst().orElse(null);
        if (home == null) home = findPreferredHome();
        if (home == null && !getSites().isEmpty()) home = getSites().get(0);
        setHome(config, home == null ? new Site() : home, false);
    }

    /**
     * 内置配置没有 home 字段时会默认取第一个源，部分源国内不可直连或封面加载失败。
     * 这里按名称优先选择国内可直连且封面可访问的源；用户后续手动切换仍以 config.getHome() 为准。
     */
    private Site findPreferredHome() {
        for (String name : HOME_PREFERRED_NAMES) {
            Site insecure = null;
            for (Site site : getSites()) {
                if (site.getApi().isEmpty() || !site.getName().contains(name)) continue;
                if (site.getApi().startsWith("https://")) return site;
                if (insecure == null) insecure = site;
            }
            if (insecure != null) return insecure;
        }
        return null;
    }

    private void initParse(Config config, JsonObject object) {
        setParses(Json.safeListElement(object, "parses").stream().map(Parse::objectFrom).distinct().collect(Collectors.toCollection(ArrayList::new)));
        setParse(config, getParses().isEmpty() ? new Parse() : getParses().stream().filter(item -> item.getName().equals(config.getParse())).findFirst().orElse(getParses().get(0)), false);
    }

    public List<Site> getSites() {
        if (sites == null) return Collections.emptyList();
        if (Setting.isAdult()) return sites;
        List<Site> visible = new ArrayList<>();
        for (Site site : sites) if (!site.isAdult()) visible.add(site);
        return visible;
    }

    private void setSites(List<Site> sites) {
        this.sites = sites;
    }

    public List<Parse> getParses() {
        return parses == null ? Collections.emptyList() : parses;
    }

    private void setParses(List<Parse> parses) {
        if (!parses.isEmpty()) parses.add(0, Parse.god());
        this.parses = parses;
    }

    public List<Doh> getDoh() {
        List<Doh> items = Doh.get(App.get());
        if (doh == null) return items;
        items.removeAll(doh);
        items.addAll(doh);
        return items;
    }

    private void setDoh(List<Doh> doh) {
        this.doh = doh;
    }

    public List<Rule> getRules() {
        return rules == null ? Collections.emptyList() : rules;
    }

    private void setRules(List<Rule> rules) {
        this.rules = rules;
        RuleConfig.get().invalidate();
    }

    public List<Parse> getParses(int type) {
        return getParses().stream().filter(item -> item.getType() == type).toList();
    }

    public List<Parse> getParses(int type, String flag) {
        List<Parse> items = getParses(type);
        List<Parse> filter = items.stream().filter(item -> item.getExt().getFlag().contains(flag)).toList();
        return filter.isEmpty() ? items : filter;
    }

    public List<String> getFlags() {
        return flags == null ? Collections.emptyList() : flags;
    }

    private void setFlags(List<String> flags) {
        this.flags = flags;
    }

    public List<String> getAds() {
        return ads == null ? Collections.emptyList() : ads;
    }

    private void setAds(List<String> ads) {
        this.ads = ads;
        RuleConfig.get().invalidate();
    }

    public Parse getParse() {
        return parse == null ? new Parse() : parse;
    }

    public void setParse(Parse parse) {
        setParse(getConfig(), parse, true);
    }

    public Site getHome() {
        return home == null ? new Site() : home;
    }

    public void setHome(Site site) {
        setHome(getConfig(), site, true);
        RefreshEvent.home();
    }

    public String getWall() {
        return TextUtils.isEmpty(wall) ? "" : wall;
    }

    public Parse getParse(String name) {
        return getParses().stream().filter(item -> item.getName().equals(name)).findFirst().orElse(new Parse());
    }

    public Site getSite(String key) {
        return getSites().stream().filter(item -> item.getKey().equals(key)).findFirst().orElse(new Site());
    }

    private void setParse(Config config, Parse parse, boolean save) {
        this.parse = parse;
        this.parse.setSelected(true);
        config.setParse(parse.getName());
        getParses().forEach(item -> item.setSelected(parse));
        if (save) config.save();
    }

    private void setHome(Config config, Site site, boolean save) {
        home = site;
        home.setSelected(true);
        config.setHome(home.getKey());
        if (save) config.save();
        getSites().forEach(item -> item.setSelected(home));
    }

    private static class Loader {
        static volatile VodConfig INSTANCE = new VodConfig();
    }
}
