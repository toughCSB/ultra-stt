package com.ultrastt.androidvoice;

final class Modes {
    static final String QUICK = "smart";

    static String quickChoice(String id) {
        return index(id) > 0 && IDS[index(id)].equals(id) ? id : QUICK;
    }

    static String label(String id) {
        return QUICK.equals(id) ? "초고속" : LABELS[index(id)];
    }

    static final String[] IDS = {"original", "minimal", "clean", "structured", "professional"};
    static final String[] LABELS = {"원문", "최소", "깔끔하게", "구조화", "전문적으로"};

    static int index(String value) {
        if (QUICK.equals(value)) return 0;
        for (int index = 0; index < IDS.length; index++) {
            if (IDS[index].equals(value)) {
                return index;
            }
        }
        return 1;
    }

    private Modes() {}
}
