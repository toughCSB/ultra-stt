package org.json;

import groovy.json.JsonSlurper;
import java.util.Map;

/** JVM-only adapter for executing usage logic with the already cached Groovy JSON parser. */
public final class JSONObject {
    private final Map<?, ?> values;

    public JSONObject(String json) {
        Object parsed = new JsonSlurper().parseText(json);
        if (!(parsed instanceof Map)) throw new IllegalArgumentException("Expected JSON object");
        values = (Map<?, ?>) parsed;
    }

    private JSONObject(Map<?, ?> values) { this.values = values; }

    public JSONObject optJSONObject(String key) {
        Object value = values.get(key);
        return value instanceof Map ? new JSONObject((Map<?, ?>) value) : null;
    }

    public Object opt(String key) { return values.get(key); }
    public boolean has(String key) { return values.containsKey(key); }
    public boolean isNull(String key) { return values.get(key) == null; }
    public String optString(String key) { return optString(key, ""); }
    public String optString(String key, String fallback) {
        Object value = values.get(key);
        return value == null ? fallback : String.valueOf(value);
    }
}
