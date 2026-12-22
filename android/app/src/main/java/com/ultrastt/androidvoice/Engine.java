package com.ultrastt.androidvoice;

final class Engine {
    static final String LEGACY = "legacy";
    static final String OPENAI = "openai";

    static String normalize(String value) {
        return OPENAI.equals(value) ? OPENAI : LEGACY;
    }

    static boolean validGoogleKeyFormat(String value) {
        if (value == null || value.length() < 24 || value.length() > 500) return false;
        for (int i = 0; i < value.length(); i++) {
            if (value.charAt(i) < 33 || value.charAt(i) > 126) return false;
        }
        return true;
    }

    private Engine() {}
}
