package com.ultrastt.androidvoice;

import org.json.JSONObject;

/** Rates verified 2026-11-17: https://developers.openai.com/api/docs/pricing
 * https://developers.openai.com/api/docs/models/gpt-6-luna
 * https://developers.openai.com/api/docs/models/gpt-transcribe
 * One token costs 100/10/500 nano-USD for standard input/cached/output.
 */
final class ApiUsagePricing {
    static Long estimateNanoUsd(String stage, String model, String tier, JSONObject usage,
            Long input, Long output, Long cached, Long cacheWrite, Long durationMillis) {
        try {
            if (ApiUsageEvent.TRANSCRIBE.equals(stage)) {
                // A transcription response may omit model, but must not name a different one.
                if ("other".equals(model) || usage == null
                        || !"duration".equals(usage.optString("type")) || durationMillis == null)
                    return null;
                return Math.multiplyExact(durationMillis, 75L); // $0.0045/min
            }
            if (!ApiUsageEvent.POLISH.equals(stage) || !"requested".equals(model) || input == null
                    || output == null || cached == null || cached > input || input > 272_000
                    || cacheWrite != null && cacheWrite > 0) return null;
            long multiplier;
            long divisor;
            if ("priority".equals(tier)) { multiplier = 2; divisor = 1; }
            else if ("default".equals(tier)) { multiplier = 1; divisor = 1; }
            else if ("flex".equals(tier)) { multiplier = 1; divisor = 2; }
            else return null;
            long regular = Math.subtractExact(input, cached);
            long base = Math.addExact(Math.addExact(Math.multiplyExact(regular, 100L),
                    Math.multiplyExact(cached, 10L)), Math.multiplyExact(output, 500L));
            return Math.multiplyExact(base, multiplier) / divisor;
        } catch (ArithmeticException ignored) {
            return null;
        }
    }

    private ApiUsagePricing() {}
}
