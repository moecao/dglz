package androidx.media3.exoplayer.text;

import androidx.media3.common.Format;
import androidx.media3.extractor.text.SubtitleParser;

/** Stub: 不支持任何格式，转录字幕解析禁用。 */
public final class SubtitleTranscriptParserFactory implements SubtitleParser.Factory {

    public SubtitleTranscriptParserFactory(SubtitleTranscript transcript) {
    }

    @Override
    public boolean supportsFormat(Format format) {
        return false;
    }

    @Override
    public int getCueReplacementBehavior(Format format) {
        return Format.CUE_REPLACEMENT_BEHAVIOR_MERGE;
    }

    @Override
    public SubtitleParser create(Format format) {
        throw new IllegalStateException("This SubtitleParser.Factory doesn't support any formats.");
    }
}
