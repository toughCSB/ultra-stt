package com.ultrastt.androidvoice;

/** Only relax node discovery for known, non-password terminal input connections. */
final class EditorCompatibility {
    static final String HERDR = "dev.herdr.app";

    static boolean keepKeyboard(String app, String id) {
        return HERDR.equals(app) || "ai.nousresearch.hermes.mobile".equals(app)
                || "com.google.android.apps.bard".equals(app)
                || ("com.google.android.googlequicksearchbox".equals(app) && id != null
                    && (id.contains(":id/assistant_robin_") || id.contains(":id/gemini_")));
    }

    static boolean geminiSheet(String app, String id) {
        return "com.google.android.googlequicksearchbox".equals(app)
                && (app + ":id/assistant_robin_input_collapsed_text_half_sheet").equals(id);
    }

    static boolean terminal(String app, int inputType, int fieldId) {
        // TYPE_CLASS_TEXT with TYPE_TEXT_FLAG_NO_SUGGESTIONS. Excludes all password
        // variations, numeric fields, TYPE_NULL and arbitrary custom views.
        return HERDR.equals(app) && inputType == 0x80001 && fieldId == -1;
    }

    static String terminalText(String text) {
        // Never inject key codes, terminal escapes or an implicit Enter.
        return text.replaceAll("[\\p{Cc}\\u2028\\u2029]+", " ").trim();
    }

    private EditorCompatibility() {}
}
