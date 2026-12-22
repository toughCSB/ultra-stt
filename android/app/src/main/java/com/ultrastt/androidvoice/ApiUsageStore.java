package com.ultrastt.androidvoice;

import android.content.Context;
import android.content.SharedPreferences;

/** Fixed two-row, app-private aggregate. No requests, response bodies or user content are stored. */
final class ApiUsageStore {
    // Bump this when changing the rates or eligibility rules in ApiUsagePricing.
    static final long PRICE_CATALOG_DATE = 20261117L;
    private static final String PRICE_CATALOG_KEY = "price_catalog_version";
    private static final Object LOCK = new Object();
    private static volatile boolean persistenceUnavailable;
    private static final String[] COUNTS = {"calls", "success", "error", "transport_unknown",
            "tier_priority", "tier_default", "tier_flex", "tier_other", "tier_unknown",
            "model_requested", "model_other", "model_unknown",
            "input_known", "input_sum", "output_known", "output_sum",
            "total_known", "total_sum", "duration_known", "duration_ms",
            "cached_known", "cached_sum", "cache_write_known", "cache_write_sum",
            "cost_known", "cost_nano_usd"};
    private final SharedPreferences store;

    ApiUsageStore(Context context) {
        this(context.getApplicationContext().getSharedPreferences("api-usage-v1", Context.MODE_PRIVATE));
    }

    ApiUsageStore(SharedPreferences store) {
        this.store = store;
    }

    static boolean persistenceUnavailable() {
        return persistenceUnavailable;
    }

    long priceCatalogDate() {
        synchronized (LOCK) { return priceCatalogDateLocked(); }
    }

    boolean priceCatalogMismatch() {
        return priceCatalogDate() != PRICE_CATALOG_DATE;
    }

    private void validateStoreLocked() {
        if (store.contains(PRICE_CATALOG_KEY)) readLong(PRICE_CATALOG_KEY);
        for (String prefix : new String[]{"t_", "p_"}) {
            for (String name : COUNTS) {
                String key = prefix + name;
                if (store.contains(key)) readLong(key);
            }
        }
    }

    private long priceCatalogDateLocked() {
        validateStoreLocked();
        if (!store.contains(PRICE_CATALOG_KEY)) {
            // An untouched store can start with today's catalog. Existing unversioned totals cannot.
            return store.getAll().isEmpty() ? PRICE_CATALOG_DATE : 0L;
        }
        return readLong(PRICE_CATALOG_KEY);
    }

    void record(ApiUsageEvent event) {
        if (event == null) return;
        String prefix = ApiUsageEvent.POLISH.equals(event.stage) ? "p_" : "t_";
        synchronized (LOCK) {
            try {
                if (priceCatalogDateLocked() != PRICE_CATALOG_DATE) {
                    throw new CatalogMismatch();
                }
                SharedPreferences.Editor edit = store.edit();
                edit.putLong(PRICE_CATALOG_KEY, PRICE_CATALOG_DATE);
                increment(edit, prefix, "calls", 1);
                increment(edit, prefix, event.outcome, 1);
                increment(edit, prefix, "tier_" + event.appliedTier, 1);
                increment(edit, prefix, "model_" + event.responseModel, 1);
                metric(edit, prefix, "input", event.inputTokens);
                metric(edit, prefix, "output", event.outputTokens);
                metric(edit, prefix, "total", event.totalTokens);
                metric(edit, prefix, "cached", event.cachedTokens);
                metric(edit, prefix, "cache_write", event.cacheWriteTokens);
                metric(edit, prefix, "cost", event.estimatedNanoUsd);
                if (event.durationMillis != null) {
                    increment(edit, prefix, "duration_known", 1);
                    increment(edit, prefix, "duration_ms", event.durationMillis);
                }
                if (!edit.commit()) throw new IllegalStateException("Usage write failed");
            } catch (CatalogMismatch | CatalogCorrupt mismatch) {
                // Preserve old totals. The UI asks for an explicit reset before new aggregation.
                throw mismatch;
            } catch (RuntimeException failure) {
                persistenceUnavailable = true;
                throw failure;
            }
        }
    }

    private void metric(SharedPreferences.Editor edit, String prefix, String name, Long value) {
        if (value == null) return;
        increment(edit, prefix, name + "_known", 1);
        increment(edit, prefix, "cost".equals(name) ? "cost_nano_usd" : name + "_sum", value);
    }

    private void increment(SharedPreferences.Editor edit, String prefix, String name, long value) {
        long old = readLong(prefix + name);
        edit.putLong(prefix + name, value > Long.MAX_VALUE - old ? Long.MAX_VALUE : old + value);
    }

    private long readLong(String key) {
        try {
            long value = store.getLong(key, 0L);
            if (value < 0) throw new CatalogCorrupt();
            return value;
        } catch (ClassCastException ignored) {
            throw new CatalogCorrupt();
        }
    }

    Row row(String stage) {
        synchronized (LOCK) {
            validateStoreLocked();
            String prefix = ApiUsageEvent.POLISH.equals(stage) ? "p_" : "t_";
            long[] values = new long[COUNTS.length];
            for (int index = 0; index < COUNTS.length; index++) values[index] = readLong(prefix + COUNTS[index]);
            return new Row(stage, values);
        }
    }

    void reset() {
        synchronized (LOCK) {
            try {
                if (!store.edit().clear().putLong(PRICE_CATALOG_KEY, PRICE_CATALOG_DATE).commit()) {
                    throw new IllegalStateException("Usage reset failed");
                }
                persistenceUnavailable = false;
            } catch (RuntimeException failure) {
                persistenceUnavailable = true;
                throw failure;
            }
        }
    }

    static final class CatalogMismatch extends IllegalStateException {
        CatalogMismatch() { super("Usage rate catalog differs; reset required"); }
    }

    static final class CatalogCorrupt extends IllegalStateException {
        CatalogCorrupt() { super("Usage aggregate is corrupt; reset required"); }
    }

    static final class Row {
        final String stage;
        final long calls, success, error, transportUnknown;
        final long tierPriority, tierDefault, tierFlex, tierOther, tierUnknown;
        final long modelRequested, modelOther, modelUnknown;
        final long inputKnown, inputSum, outputKnown, outputSum, totalKnown, totalSum;
        final long durationKnown, durationMillis;
        final long cachedKnown, cachedSum, cacheWriteKnown, cacheWriteSum, costKnown, costNanoUsd;

        Row(String stage, long[] v) {
            this.stage = stage;
            calls = v[0]; success = v[1]; error = v[2]; transportUnknown = v[3];
            tierPriority = v[4]; tierDefault = v[5]; tierFlex = v[6]; tierOther = v[7]; tierUnknown = v[8];
            modelRequested = v[9]; modelOther = v[10]; modelUnknown = v[11];
            inputKnown = v[12]; inputSum = v[13]; outputKnown = v[14]; outputSum = v[15];
            totalKnown = v[16]; totalSum = v[17]; durationKnown = v[18]; durationMillis = v[19];
            cachedKnown = v[20]; cachedSum = v[21]; cacheWriteKnown = v[22]; cacheWriteSum = v[23];
            costKnown = v[24]; costNanoUsd = v[25];
        }
    }
}
