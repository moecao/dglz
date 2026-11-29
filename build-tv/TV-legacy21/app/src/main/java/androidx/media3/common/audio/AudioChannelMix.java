package androidx.media3.common.audio;

public final class AudioChannelMix {
    private AudioChannelMix() {}

    public static float[][] createFrontCenterGainMix(int channelCount, float gainFactor) { return identity(channelCount); }
    public static float[][] createStereoMix(int channelCount, boolean reverse) { return identity(channelCount); }
    public static float[][] createMonoMix(int channelCount) { return identity(channelCount); }
    public static float[][] createFrontBalanceMix(int channelCount, float balance) { return identity(channelCount); }
    public static float[][] compose(float[][] mix, float[][] next) { return mix; }

    private static float[][] identity(int channelCount) {
        float[][] mix = new float[channelCount][channelCount];
        for (int channel = 0; channel < channelCount; channel++) mix[channel][channel] = 1.0f;
        return mix;
    }
}
