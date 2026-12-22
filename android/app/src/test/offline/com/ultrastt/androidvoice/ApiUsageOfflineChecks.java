package com.ultrastt.androidvoice;

import android.content.SharedPreferences;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.HashMap;
import java.util.Map;

/** Runs real usage event, pricing and store code without an APK, network, or app data. */
public final class ApiUsageOfflineChecks {
    private static int checks;

    public static void main(String[] args) {
        ApiUsageEvent duration = ApiUsageEvent.fromResponse(ApiUsageEvent.TRANSCRIBE,
                ApiUsageEvent.SUCCESS, "{\"usage\":{\"type\":\"duration\",\"seconds\":2.5}}");
        check(duration.durationMillis == 2500 && duration.estimatedNanoUsd == 187500,
                "top-level usage.seconds prices transcription with omitted response model");
        ApiUsageEvent wrongModel = ApiUsageEvent.fromResponse(ApiUsageEvent.TRANSCRIBE,
                ApiUsageEvent.SUCCESS, "{\"model\":\"other-family\",\"usage\":{\"type\":\"duration\",\"seconds\":2.5}}");
        check("other".equals(wrongModel.responseModel) && wrongModel.estimatedNanoUsd == null,
                "unexpected transcription response model is unpriced");
        String polish = "{\"model\":\"gpt-6-luna\",\"service_tier\":\"priority\","
                + "\"usage\":{\"input_tokens\":100,\"output_tokens\":20,"
                + "\"input_tokens_details\":{\"cached_tokens\":10,\"cache_write_tokens\":0}}}";
        ApiUsageEvent priced = ApiUsageEvent.fromResponse(ApiUsageEvent.POLISH,
                ApiUsageEvent.SUCCESS, polish);
        check(priced.estimatedNanoUsd == 38200 && priced.cachedTokens == 10,
                "Luna price uses observed cache and applied priority tier");
        ApiUsageEvent noCache = ApiUsageEvent.fromResponse(ApiUsageEvent.POLISH,
                ApiUsageEvent.SUCCESS, polish.replace("\"cached_tokens\":10,", ""));
        check(noCache.cachedTokens == null && noCache.estimatedNanoUsd == null,
                "missing cached_tokens is unknown, not zero");

        MemoryPreferences memory = new MemoryPreferences();
        ApiUsageStore store = new ApiUsageStore(memory.proxy());
        store.record(duration);
        check(store.priceCatalogDate() == 20261117L && store.row(ApiUsageEvent.TRANSCRIBE).costNanoUsd == 187500,
                "response-time cost and rate date are stored as numbers");
        memory.values.put("price_catalog_version", 20260101L);
        boolean oldBlocked = false;
        try { store.record(priced); } catch (ApiUsageStore.CatalogMismatch expected) { oldBlocked = true; }
        check(oldBlocked && store.priceCatalogDate() == 20260101L
                && store.row(ApiUsageEvent.TRANSCRIBE).costNanoUsd == 187500
                && store.row(ApiUsageEvent.POLISH).calls == 0,
                "catalog mismatch preserves old subtotal and blocks new aggregation");
        store.reset();
        check(store.priceCatalogDate() == 20261117L && store.row(ApiUsageEvent.TRANSCRIBE).calls == 0,
                "explicit reset selects current catalog");

        memory.values.put("p_calls", "corrupt-original");
        boolean readBlocked = false;
        boolean writeBlocked = false;
        try { store.row(ApiUsageEvent.POLISH); } catch (ApiUsageStore.CatalogCorrupt expected) { readBlocked = true; }
        try { store.record(duration); } catch (ApiUsageStore.CatalogCorrupt expected) { writeBlocked = true; }
        check(readBlocked && writeBlocked && "corrupt-original".equals(memory.values.get("p_calls"))
                && !memory.values.containsKey("t_calls"),
                "corrupt aggregate blocks display/write and preserves original value");
        store.reset();
        check(!memory.values.containsKey("p_calls") && store.row(ApiUsageEvent.POLISH).calls == 0,
                "only explicit reset recovers corrupt aggregate");

        memory.rejectCommit = true;
        boolean failedWrite = false;
        try { store.record(duration); } catch (IllegalStateException expected) { failedWrite = true; }
        check(failedWrite && ApiUsageStore.persistenceUnavailable()
                && !memory.values.containsKey("t_calls"),
                "commit failure marks usage unavailable without claiming a persisted call");
        memory.rejectCommit = false;
        store.reset();
        check(!ApiUsageStore.persistenceUnavailable(), "successful reset clears write-failure warning");
        System.out.println("PASS: " + checks + " offline API usage checks");
    }

    private static void check(boolean condition, String label) {
        checks++;
        if (!condition) throw new AssertionError(label);
    }

    private static final class MemoryPreferences implements InvocationHandler {
        final Map<String, Object> values = new HashMap<>();
        boolean rejectCommit;

        SharedPreferences proxy() {
            return (SharedPreferences) Proxy.newProxyInstance(SharedPreferences.class.getClassLoader(),
                    new Class[]{SharedPreferences.class}, this);
        }

        @Override public Object invoke(Object proxy, Method method, Object[] args) {
            switch (method.getName()) {
                case "getAll": return new HashMap<>(values);
                case "contains": return values.containsKey(args[0]);
                case "getLong": {
                    Object value = values.get(args[0]);
                    if (value == null) return args[1];
                    if (!(value instanceof Long)) throw new ClassCastException();
                    return value;
                }
                case "edit": return editor();
                default: throw new UnsupportedOperationException(method.getName());
            }
        }

        private SharedPreferences.Editor editor() {
            Map<String, Object> changes = new HashMap<>();
            boolean[] clear = {false};
            return (SharedPreferences.Editor) Proxy.newProxyInstance(
                    SharedPreferences.Editor.class.getClassLoader(),
                    new Class[]{SharedPreferences.Editor.class}, (proxy, method, args) -> {
                        switch (method.getName()) {
                            case "putLong": case "putString": changes.put((String) args[0], args[1]); return proxy;
                            case "remove": changes.put((String) args[0], null); return proxy;
                            case "clear": clear[0] = true; return proxy;
                            case "commit":
                                if (rejectCommit) return false;
                                if (clear[0]) values.clear();
                                for (Map.Entry<String, Object> change : changes.entrySet()) {
                                    if (change.getValue() == null) values.remove(change.getKey());
                                    else values.put(change.getKey(), change.getValue());
                                }
                                return true;
                            default: throw new UnsupportedOperationException(method.getName());
                        }
                    });
        }
    }
}
