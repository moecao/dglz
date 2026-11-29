package androidx.media3.common.audio;

import java.nio.ByteBuffer;

public final class AudioEffectProcessor extends BaseAudioProcessor {

    public AudioEffectProcessor() {
    }

    @Override
    protected AudioFormat onConfigure(AudioFormat inputAudioFormat) {
        return inputAudioFormat;
    }

    @Override
    public void queueInput(ByteBuffer inputBuffer) {
        int size = inputBuffer.remaining();
        if (size == 0) return;
        ByteBuffer output = replaceOutputBuffer(size);
        output.put(inputBuffer);
        output.flip();
    }

    public void setParameters(AudioEffectParameters parameters, boolean softwareEqualizer) {
    }

    public void resetParameters() {
    }
}
