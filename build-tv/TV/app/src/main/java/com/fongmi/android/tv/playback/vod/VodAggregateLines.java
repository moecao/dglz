package com.fongmi.android.tv.playback.vod;

import android.text.TextUtils;

import com.fongmi.android.tv.bean.Flag;
import com.fongmi.android.tv.bean.Vod;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * 聚合播放线路池：把当前源与其余候选源的线路合并成一条按源速度排序的列表。
 * 每个线路带上所属源的 key/id/名称，切换线路时若源不同会先切源再播放。
 */
final class VodAggregateLines {

    private static final class Entry {

        private final String key;
        private final String id;
        private String name;
        private final int order;
        private long speedMs = Long.MAX_VALUE;
        private final List<Flag> lines = new ArrayList<>();

        private Entry(String key, String id, String name, int order) {
            this.key = key;
            this.id = id;
            this.name = name;
            this.order = order;
        }

        private Flag find(String flag) {
            for (Flag line : lines) if (line.getFlag().equals(flag)) return line;
            return null;
        }
    }

    private final Map<String, Entry> entries = new LinkedHashMap<>();
    private final Map<String, Vod> vods = new HashMap<>();
    private final List<Flag> ordered = new ArrayList<>();
    private int nextOrder = 1;

    static String identity(String key, String id) {
        return (key == null ? "" : key) + "|" + (id == null ? "" : id);
    }

    static String label(String sourceName, String flag) {
        return TextUtils.isEmpty(sourceName) ? flag : sourceName + " · " + flag;
    }

    void reset() {
        entries.clear();
        vods.clear();
        ordered.clear();
        nextOrder = 1;
    }

    void setSources(List<Vod> items) {
        for (Vod item : items) {
            if (item == null) continue;
            Entry entry = entries.computeIfAbsent(identity(item.getSiteKey(), item.getId()), k -> new Entry(item.getSiteKey(), item.getId(), item.getSiteName(), nextOrder++));
            if (TextUtils.isEmpty(entry.name)) entry.name = item.getSiteName();
            entry.speedMs = Math.min(entry.speedMs, item.getSpeedMs());
            vods.put(entry.key + "|" + entry.id, item);
        }
        rebuild();
    }

    void addPrimary(String key, String id, String name, List<Flag> flags) {
        Entry entry = entries.computeIfAbsent(identity(key, id), k -> new Entry(key, id, name, 0));
        Vod source = vods.get(identity(key, id));
        if (source != null) entry.speedMs = Math.min(entry.speedMs, source.getSpeedMs());
        mergeEntry(entry, flags);
        vods.computeIfAbsent(identity(key, id), k -> {
            Vod vod = new Vod();
            vod.setSite(com.fongmi.android.tv.bean.Site.get(key, name));
            vod.setId(id);
            vod.setName(name);
            return vod;
        });
        rebuild();
    }

    boolean merge(String key, String id, String name, List<Flag> flags) {
        if (flags == null || flags.isEmpty()) return false;
        Entry entry = entries.computeIfAbsent(identity(key, id), k -> new Entry(key, id, name, nextOrder++));
        if (TextUtils.isEmpty(entry.name)) entry.name = name;
        boolean changed = mergeEntry(entry, flags);
        if (changed) rebuild();
        return changed;
    }

    private boolean mergeEntry(Entry entry, List<Flag> flags) {
        boolean changed = false;
        for (int i = 0; i < flags.size(); i++) {
            Flag source = flags.get(i);
            if (source == null) continue;
            String raw = source.getFlag();
            if (TextUtils.isEmpty(raw)) raw = "线路" + (i + 1);
            Flag line = entry.find(raw);
            if (line == null) {
                source.setFlag(raw);
                source.setSourceKey(entry.key);
                source.setSourceId(entry.id);
                source.setSourceName(entry.name);
                source.setShow(label(entry.name, raw));
                entry.lines.add(source);
                changed = true;
            } else {
                if (!TextUtils.equals(line.getShow(), label(entry.name, raw))) line.setShow(label(entry.name, raw));
                if (!line.getEpisodes().equals(source.getEpisodes())) {
                    line.getEpisodes().clear();
                    line.getEpisodes().addAll(source.getEpisodes());
                    changed = true;
                }
            }
        }
        return changed;
    }

    private List<Entry> sortedEntries() {
        List<Entry> list = new ArrayList<>(entries.values());
        // 当前播放源（order=0）固定在最前，其余按源搜索速度升序，速度相同再按加入顺序
        list.sort((a, b) -> {
            if (a.order == 0 || b.order == 0) {
                if (a.order != b.order) return a.order == 0 ? -1 : 1;
            }
            int speed = Long.compare(a.speedMs, b.speedMs);
            return speed != 0 ? speed : Integer.compare(a.order, b.order);
        });
        return list;
    }

    private void rebuild() {
        ordered.clear();
        for (Entry entry : sortedEntries()) ordered.addAll(entry.lines);
    }

    List<Flag> getLines() {
        return ordered;
    }

    boolean isEmpty() {
        return ordered.isEmpty();
    }

    Flag find(String key, String id, String flag) {
        Entry entry = entries.get(identity(key, id));
        return entry == null ? null : entry.find(flag);
    }

    Flag findFirst(String key, String id) {
        Entry entry = entries.get(identity(key, id));
        return entry == null || entry.lines.isEmpty() ? null : entry.lines.get(0);
    }

    /**
     * 取下一个尚未尝试过的候选源（不含当前源），用于线路池没有第二条可用线路时直接换源。
     * 不要求该源已经合并到线路，换源后会重新拉详情。
     */
    Vod nextSource(String key, String id, Set<String> tried) {
        for (Entry entry : sortedEntries()) {
            if (TextUtils.equals(entry.key, key) && TextUtils.equals(entry.id, id)) continue;
            String identity = identity(entry.key, entry.id);
            if (tried != null && !tried.add(identity)) continue;
            return toVod(entry);
        }
        return null;
    }

    private Vod toVod(Entry entry) {
        String identity = identity(entry.key, entry.id);
        Vod vod = vods.get(identity);
        if (vod != null) return vod;
        vod = new Vod();
        vod.setSite(com.fongmi.android.tv.bean.Site.get(entry.key, entry.name));
        vod.setId(entry.id);
        vod.setName(entry.name);
        return vod;
    }

    Vod sourceOf(Flag flag) {
        if (flag == null || !flag.hasSource()) return null;
        Entry entry = entries.get(identity(flag.getSourceKey(), flag.getSourceId()));
        if (entry != null) return toVod(entry);
        return vods.get(identity(flag.getSourceKey(), flag.getSourceId()));
    }
}
