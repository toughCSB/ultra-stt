package com.ultrastt.androidvoice;

import org.json.JSONObject;

/** Only fixed, non-content metadata may cross into the persistent usage store. */
final class ApiUsageEvent {
    static final String TRANSCRIBE = "transcription";
    static final String POLISH = "polish";
    static final String SUCCESS = "success";
    static final String ERROR = "error";
    static final String TRANSPORT_UNKNOWN = "transport_unknown";

    final String stage;
    final String outcome;
    final String requestedTier;
    final String appliedTier;
    final String responseModel;
    final Long inputTokens;
    final Long outputTokens;
    final Long totalTokens;
    final Long durationMillis;
    final Long cachedTokens;
    final Long cacheWriteTokens;
    final Long estimatedNanoUsd;

    private ApiUsageEvent(String stage, String outcome, String appliedTier,
            String responseModel, Long inputTokens, Long outputTokens, Long totalTokens, Long durationMillis,
            Long cachedTokens, Long cacheWriteTokens, Long estimatedNanoUsd) {
        this.stage = POLISH.equals(stage) ? POLISH : TRANSCRIBE;
        this.outcome = SUCCESS.equals(outcome) ? SUCCESS : ERROR.equals(outcome) ? ERROR : TRANSPORT_UNKNOWN;
        this.requestedTier = POLISH.equals(stage) ? "priority" : "none";
        this.appliedTier = tier(appliedTier);
        this.responseModel = responseModel;
        this.inputTokens = inputTokens;
        this.outputTokens = outputTokens;
        this.totalTokens = totalTokens;
        this.durationMillis = durationMillis;
        this.cachedTokens = cachedTokens;
        this.cacheWriteTokens = cacheWriteTokens;
        this.estimatedNanoUsd = estimatedNanoUsd;
    }

    static ApiUsageEvent fromResponse(String stage, String outcome, String body) {
        JSONObject value = null;
        try { if (body != null) value = new JSONObject(body); } catch (Exception ignored) {}
        JSONObject usage = value == null ? null : value.optJSONObject("usage");
        String expected = POLISH.equals(stage) ? "gpt-6-luna" : "gpt-transcribe";
        String model = value == null ? "unknown" : value.optString("model", "");
        model = model.isEmpty() ? "unknown" : expected.equals(model) ? "requested" : "other";
        String tier = value == null ? null : value.optString("service_tier", null);
        Long input = count(usage, "input_tokens");
        Long output = count(usage, "output_tokens");
        Long total = count(usage, "total_tokens");
        Long duration = duration(usage);
        JSONObject details = usage == null ? null : usage.optJSONObject("input_tokens_details");
        Long cached = count(details, "cached_tokens");
        Long cacheWrite = count(details, "cache_write_tokens");
        Long cost = ApiUsagePricing.estimateNanoUsd(stage, model, tier, usage, input, output,
                cached, cacheWrite, duration);
        return new ApiUsageEvent(stage, outcome, tier, model, input, output, total, duration,
                cached, cacheWrite, cost);
    }

    static ApiUsageEvent transportUnknown(String stage) {
        return new ApiUsageEvent(stage, TRANSPORT_UNKNOWN, null, "unknown", null, null, null, null,
                null, null, null);
    }

    private static String tier(String value) {
        if ("priority".equals(value) || "default".equals(value) || "flex".equals(value)) return value;
        return value == null || value.isEmpty() ? "unknown" : "other";
    }

    private static Long count(JSONObject value, String key) {
        if (value == null || !value.has(key) || value.isNull(key)) return null;
        Object number = value.opt(key);
        if (!(number instanceof Number)) return null;
        try {
            java.math.BigInteger parsed = new java.math.BigDecimal(number.toString()).toBigIntegerExact();
            return parsed.signum() >= 0 && parsed.compareTo(java.math.BigInteger.valueOf(Long.MAX_VALUE)) <= 0
                    ? parsed.longValue() : null;
        } catch (NumberFormatException | ArithmeticException ignored) { return null; }
    }

    private static Long duration(JSONObject value) {
        if (value == null) return null;
        JSONObject nested = value.optJSONObject("duration");
        Object number = nested == null ? value.opt("seconds") : nested.opt("seconds");
        if (!(number instanceof Number)) number = value.opt("duration_seconds");
        if (!(number instanceof Number)) return null;
        double seconds = ((Number) number).doubleValue();
        return Double.isFinite(seconds) && seconds >= 0 && seconds < Long.MAX_VALUE / 1000d
                ? Math.round(seconds * 1000d) : null;
    }
}
