package com.ultrastt.androidvoice;

import java.util.Arrays;

/** Rules for sending a dictation as a chain of short turns. Same values as the desktop app. */
final class LiveSpeech {
    /** 16 kHz mono 16-bit PCM. */
    static final int SECOND = 32000;
    static final int FRAME = SECOND / 10;
    private static final int TICK = SECOND / 50;
    /** Louder than this always counts as speech for the idle stop. */
    static final double LOUD = 0.012;

    /** Loudness of every 20 ms between two byte offsets. */
    static double[] ticks(byte[] pcm, int from, int to) {
        double[] levels = new double[Math.max(0, to - from + TICK - 1) / TICK];
        for (int tick = 0; tick < levels.length; tick++) {
            int start = from + tick * TICK;
            int end = Math.min(start + TICK, to);
            double sum = 0;
            for (int i = start; i + 1 < end; i += 2) {
                double sample = (short) ((pcm[i] & 0xff) | pcm[i + 1] << 8) / 32768.0;
                sum += sample * sample;
            }
            levels[tick] = Math.sqrt(sum / Math.max(1, (end - start) / 2));
        }
        return levels;
    }

    /** The loudness of speech, whatever the microphone gain: its 90th percentile. */
    static double voiceLevel(byte[] pcm, int from, int to) {
        double[] levels = ticks(pcm, from, to);
        Arrays.sort(levels);
        return levels.length == 0 ? 0 : levels[levels.length * 9 / 10];
    }

    /**
     * The speaker pauses at the end of the turn. A long turn accepts a noisier pause, and in the
     * end any point, because Google would cut it off otherwise.
     */
    static boolean turnIsOver(byte[] pcm, int length, int target) {
        if (length < target) return false;
        if (length >= target * 5L / 2) return true;
        double ratio = length < target * 5L / 3 ? 0.2 : 0.45;
        double limit = voiceLevel(pcm, Math.max(0, length - 10 * SECOND), length) * ratio;
        for (double level : ticks(pcm, Math.max(0, length - SECOND / 2), length)) {
            if (level > limit) return false;
        }
        return true;
    }

    /** Nothing but pauses and at most a click, compared with earlier speech. */
    static boolean isSilence(byte[] pcm, int length, double voice) {
        int loud = 0;
        for (double level : ticks(pcm, 0, length)) {
            if (level > voice * 0.15) loud++;
        }
        return loud * TICK <= SECOND / 25;
    }

    /** Letters and digits only, to compare how much two versions of a text say. */
    static int substance(String text) {
        return (int) text.codePoints().filter(Character::isLetterOrDigit).count();
    }

    /** Drops hesitation sounds that stand apart ("음, ", "어... "). Everything else stays. */
    static String tidy(String text) {
        StringBuilder kept = new StringBuilder();
        for (String word : text.split(" ")) {
            String sound = word.replaceFirst("[,.…]+$", "");
            boolean hesitation = sound.length() < word.length()
                    && (sound.equals("음") || sound.equals("어") || sound.equals("흠")
                    || sound.equals("으음") || sound.equals("어어"));
            if (!hesitation) kept.append(kept.length() == 0 ? "" : " ").append(word);
        }
        return substance(kept.toString()) == 0 ? text : kept.toString();
    }

    /** What Google has reported for one turn. */
    static final class TurnText {
        private final StringBuilder confirmed = new StringBuilder();
        /** Latest hypothesis not confirmed yet. Used only if its confirmation never comes. */
        private String interim = "";
        private int most;

        void interim(String text) {
            interim = text;
        }

        void confirm(String text) {
            int length = substance(text);
            int recognized = substance(interim);
            // A confirmation that lost a large part of what was already recognized.
            confirmed.append(recognized > length + 12 && length * 10 < recognized * 7 ? interim : text);
            interim = "";
        }

        /** True when more speech has been recognized than before. */
        boolean grew() {
            int now = substance(confirmed.toString()) + substance(interim);
            boolean grew = now > most;
            most = Math.max(most, now);
            return grew;
        }

        boolean heard() {
            return most > 0;
        }

        boolean settled() {
            return interim.isEmpty();
        }

        String text() {
            return (confirmed + interim).trim();
        }
    }

    private LiveSpeech() {}
}
