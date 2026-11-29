/*
 * Copyright (C) 2026 The Android Open Source Project
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 *
 */
package androidx.media3.ui.danmaku.fetcher;

import android.net.Uri;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.ui.danmaku.Danmaku;
import androidx.media3.ui.danmaku.parser.BiliParser;
import com.google.common.collect.ImmutableMap;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.List;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.zip.Inflater;
import java.util.zip.InflaterInputStream;
import okhttp3.Headers;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;

/** Fetches danmaku data for Bilibili video page URIs. */
@UnstableApi
public final class BiliFetcher implements Fetcher {

  /** Shared instance. */
  public static final BiliFetcher INSTANCE = new BiliFetcher();

  private static final Pattern RE_CID = Pattern.compile("\"cid\"\\s*:\\s*(\\d+)");
  private static final Pattern RE_BVID = Pattern.compile("/video/(BV[0-9A-Za-z]+)");
  private static final Pattern RE_AID = Pattern.compile("/video/av(\\d+)");
  private static final Pattern RE_DM_CID = Pattern.compile("^/(\\d+)\\.xml$");
  private static final String COMMENT_URL = "https://comment.bilibili.com/%s.xml";
  private static final String VIEW_URL = "https://api.bilibili.com/x/web-interface/view?";
  private static final String PAGELIST_URL = "https://api.bilibili.com/x/player/pagelist?";
  private static final String COOKIE =
      "buvid3="
          + java.util.UUID.randomUUID().toString().toUpperCase()
          + "infoc; b_nut="
          + (System.currentTimeMillis() / 1000);
  private static final ImmutableMap<String, String> HEADERS =
      FetcherUtil.headers("https://www.bilibili.com", "https://www.bilibili.com/");
  private static final ImmutableMap<String, String> API_HEADERS =
      ImmutableMap.of(
          "Origin", "https://www.bilibili.com",
          "Referer", "https://www.bilibili.com/",
          "User-Agent", FetcherUtil.UA,
          "Cookie", COOKIE);

  private BiliFetcher() {}

  @Override
  public boolean accepts(Uri uri) {
    String host = uri.getHost();
    if ("comment.bilibili.com".equals(host)) return RE_DM_CID.matcher(uri.getPath() == null ? "" : uri.getPath()).matches();
    return "www.bilibili.com".equals(host) || "m.bilibili.com".equals(host);
  }

  @Override
  public Session prepare(Uri uri, OkHttpClient client, long durationMs) throws IOException {
    // 直接指向弹幕 XML（comment.bilibili.com/{cid}.xml）：cid 已知，无需再解析页面
    if ("comment.bilibili.com".equals(uri.getHost())) {
      Matcher dm = RE_DM_CID.matcher(uri.getPath() == null ? "" : uri.getPath());
      if (dm.matches()) return new BiliSession(dm.group(1), client);
    }
    String cid = fetchCidFromApi(uri, client);
    if (cid == null) {
      // 部分旧链接或番剧链接只能从页面源码中提取 cid
      String pageHtml = FetcherUtil.fetchString(client, uri.toString(), HEADERS);
      Matcher matcher = RE_CID.matcher(pageHtml);
      if (matcher.find()) cid = matcher.group(1);
    }
    if (cid == null) {
      throw new IOException("Cannot extract cid from Bilibili page: " + uri);
    }
    return new BiliSession(cid, client);
  }

  /** B 站网页源码对无 cookie 的请求不返回播放数据，改用开放的视频信息接口取 cid。 */
  private static String fetchCidFromApi(Uri uri, OkHttpClient client) {
    String url = uri.toString();
    Matcher bv = RE_BVID.matcher(url);
    Matcher av = RE_AID.matcher(url);
    String query = bv.find() ? "bvid=" + bv.group(1) : av.find() ? "aid=" + av.group(1) : null;
    if (query == null) return null;
    // 合集/分P：按 ?p=N 取对应分P的 cid，否则所有集都会拿到第 1 集的弹幕
    String page = uri.getQueryParameter("p");
    if (page != null) {
      String cid = fetchCidByPage(client, query, page);
      if (cid != null) return cid;
    }
    try {
      String json = FetcherUtil.fetchString(client, VIEW_URL + query, API_HEADERS);
      Matcher matcher = RE_CID.matcher(json);
      return matcher.find() ? matcher.group(1) : null;
    } catch (IOException e) {
      return null;
    }
  }

  /** 分P视频：从 pagelist 里取第 N 个分P的 cid。 */
  private static String fetchCidByPage(OkHttpClient client, String query, String page) {
    int index;
    try {
      index = Integer.parseInt(page) - 1;
    } catch (NumberFormatException e) {
      return null;
    }
    if (index < 0) return null;
    try {
      String json = FetcherUtil.fetchString(client, PAGELIST_URL + query, API_HEADERS);
      Matcher matcher = RE_CID.matcher(json);
      int current = 0;
      while (matcher.find()) {
        if (current == index) return matcher.group(1);
        current++;
      }
    } catch (IOException ignored) {
    }
    return null;
  }

  private static final class BiliSession implements Fetcher.Session {

    private final String cid;
    private final OkHttpClient client;

    BiliSession(String cid, OkHttpClient client) {
      this.cid = cid;
      this.client = client;
    }

    @Override
    public int segmentCount() {
      return 1;
    }

    @Override
    public List<Danmaku> fetchSegment(int segmentNumber) throws IOException {
      byte[] data = fetchComment(client, String.format(Locale.US, COMMENT_URL, cid));
      return BiliParser.INSTANCE.parse(new ByteArrayInputStream(data));
    }

    /**
     * 弹幕 XML 接口固定返回 deflate 压缩内容，OkHttp 只自动处理 gzip，需要手动解压。
     */
    private static byte[] fetchComment(OkHttpClient client, String url) throws IOException {
      Request request = new Request.Builder().url(url).headers(Headers.of(HEADERS)).build();
      try (Response response = client.newCall(request).execute()) {
        if (!response.isSuccessful()) throw new IOException("HTTP " + response.code() + " for " + url);
        byte[] data = response.body().bytes();
        String encoding = response.header("Content-Encoding");
        if (encoding != null && encoding.toLowerCase(Locale.US).contains("deflate")) {
          return inflate(data);
        }
        return data;
      }
    }

    private static byte[] inflate(byte[] data) {
      try {
        return inflate(data, false);
      } catch (IOException zlibError) {
        try {
          return inflate(data, true);
        } catch (IOException rawError) {
          return data;
        }
      }
    }

    private static byte[] inflate(byte[] data, boolean raw) throws IOException {
      Inflater inflater = new Inflater(raw);
      try (InputStream in = new InflaterInputStream(new ByteArrayInputStream(data), inflater);
          ByteArrayOutputStream out = new ByteArrayOutputStream()) {
        byte[] buffer = new byte[1024];
        int read;
        while ((read = in.read(buffer)) != -1) out.write(buffer, 0, read);
        return out.toByteArray();
      } finally {
        inflater.end();
      }
    }
  }
}
