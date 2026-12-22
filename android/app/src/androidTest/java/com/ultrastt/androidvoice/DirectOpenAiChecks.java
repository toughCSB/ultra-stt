package com.ultrastt.androidvoice;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Bundle;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

import okhttp3.OkHttpClient;
import okhttp3.Protocol;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;
import okio.Buffer;

public final class DirectOpenAiChecks extends Instrumentation {
    private int checks;

    @Override
    public void onCreate(Bundle arguments) {
        super.onCreate(arguments);
        start();
    }

    @Override
    public void onStart() {
        Bundle result = new Bundle();
        int status = Activity.RESULT_CANCELED;
        try {
            Context testContext = new android.content.ContextWrapper(getTargetContext()) {
                @Override
                public Context getApplicationContext() { return this; }
                @Override
                public SharedPreferences getSharedPreferences(String name, int mode) {
                    return super.getSharedPreferences("qa-direct-" + name, mode);
                }
            };
            SharedPreferences store = testContext.getSharedPreferences("voice-settings", Context.MODE_PRIVATE);
            store.edit().clear().commit();
            store.edit().putString("endpoint", "https://sb.example.ts.net/v1/audio/transcriptions")
                    .putString("token-encrypted", "legacy-sentinel")
                    .putString("paired-address", "100.101.102.103").commit();
            Preferences preferences = new Preferences(testContext);
            check(Engine.LEGACY.equals(preferences.engine()), "Legacy engine is the default");
            preferences.saveOpenAiKey("test-only-key");
            preferences.engine(Engine.OPENAI);
            check(Engine.OPENAI.equals(preferences.engine()) && "test-only-key".equals(preferences.openAiKey()),
                    "Direct mode and encrypted key survive a preference reload");
            check(!store.getString("openai-key-encrypted", "").contains("test-only-key"),
                    "OpenAI key is not stored as plaintext");
            preferences.engine(Engine.LEGACY);
            check("legacy-sentinel".equals(store.getString("token-encrypted", ""))
                    && "100.101.102.103".equals(store.getString("paired-address", "")),
                    "Engine changes preserve legacy authentication and pairing");
            preferences.clearOpenAiKey();
            check(!preferences.hasOpenAiKey() && "legacy-sentinel".equals(store.getString("token-encrypted", "")),
                    "Clearing the direct key preserves legacy credentials");
            check(HttpTransport.openAiClient().dns() == okhttp3.Dns.SYSTEM
                    && !HttpTransport.openAiClient().followRedirects()
                    && !HttpTransport.openAiClient().followSslRedirects(),
                    "OpenAI transport uses system DNS and never follows redirects");
            List<Request> probes = new ArrayList<>();
            OkHttpClient probeClient = HttpTransport.openAiClient().newBuilder().addInterceptor(chain -> {
                probes.add(chain.request());
                return response(chain.request(), 200, "{\"id\":\"test-model\",\"object\":\"model\"}");
            }).build();
            check(DirectOpenAi.checkConnection(probeClient, "test-only-key").verified,
                    "Connection probe accepts authenticated model metadata");
            check(probes.size() == 2 && probes.stream().allMatch(request -> "GET".equals(request.method())
                    && request.url().encodedPath().startsWith("/v1/models/") && request.body() == null),
                    "Connection probes never upload audio or request paid generation");
            OkHttpClient denied = HttpTransport.openAiClient().newBuilder().addInterceptor(chain ->
                    response(chain.request(), 401, "{}")).build();
            check(!DirectOpenAi.checkConnection(denied, "invalid-test-key").verified,
                    "Rejected key cannot be reported as connected");
            check(!DirectOpenAi.checkConnection(probeClient, "").verified && probes.size() == 2,
                    "Missing key does not make a request");

            List<Request> requests = new ArrayList<>();
            OkHttpClient mocked = new OkHttpClient.Builder().followRedirects(false).followSslRedirects(false)
                    .addInterceptor(chain -> {
                        Request request = chain.request();
                        requests.add(request);
                        String body = request.url().encodedPath().endsWith("/audio/transcriptions")
                                ? "{\"text\":\"raw sentence\"}" : "{\"error\":{\"message\":\"mock failure\"}}";
                        return response(request, 200, body);
                    }).build();
            List<String> warnings = new ArrayList<>();
            String raw = DirectOpenAi.process(mocked, "test-only-key", new byte[]{1, 2, 3}, "structured",
                    true, new AtomicBoolean(), active -> {}, warnings::add);
            check("raw sentence".equals(raw), "Failed polish returns complete raw transcription");
            check(warnings.size() == 1 && warnings.get(0).contains("원문"),
                    "Raw fallback is explicitly surfaced to the caller");
            check(requests.size() == 2 && DirectOpenAi.TRANSCRIPTIONS.equals(requests.get(0).url().toString())
                    && DirectOpenAi.RESPONSES.equals(requests.get(1).url().toString()),
                    "Both calls use fixed OpenAI endpoints");
            for (Request request : requests) {
                check("Bearer test-only-key".equals(request.header("Authorization"))
                        && request.header("x-ultra-stt-polish-style") == null
                        && request.header("x-ultra-stt-polish-enabled") == null,
                        "Direct requests never carry SB authentication or control headers");
            }
            Buffer audioBody = new Buffer();
            requests.get(0).body().writeTo(audioBody);
            String multipart = audioBody.readUtf8();
            check(multipart.contains("name=\"languages[]\"") && multipart.contains("ko")
                    && !multipart.contains("name=\"language\"") && multipart.contains("gpt-transcribe"),
                    "Transcription uses plural Korean language hints");
            Buffer polishBody = new Buffer();
            requests.get(1).body().writeTo(polishBody);
            String json = polishBody.readUtf8();
            check(json.contains("\"reasoning\":{\"effort\":\"medium\"}")
                    && json.contains("\"service_tier\":\"priority\"")
                    && json.contains("\"store\":false") && json.contains("\"max_output_tokens\":8192")
                    && !json.contains("temperature"),
                    "Responses polish uses medium reasoning, priority, no storage and a bounded output");
            check("polished".equals(DirectOpenAi.parsePolish("{\"status\":\"completed\",\"error\":null,"
                    + "\"output\":[{\"type\":\"reasoning\"},{\"type\":\"message\",\"role\":\"assistant\","
                    + "\"status\":\"completed\",\"content\":[{\"type\":\"output_text\",\"text\":\"polished\"}]}]}")),
                    "Only a completed assistant output_text is accepted");
            for (String invalid : new String[]{
                    "{\"status\":\"incomplete\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"status\":\"completed\",\"content\":[{\"type\":\"output_text\",\"text\":\"partial\"}]}]}",
                    "{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"status\":\"incomplete\",\"content\":[{\"type\":\"output_text\",\"text\":\"partial\"}]}]}",
                    "{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"status\":\"completed\",\"content\":[{\"type\":\"refusal\",\"refusal\":\"no\"}]}]}"}) {
                boolean rejectedPolish = false;
                try {
                    DirectOpenAi.parsePolish(invalid);
                } catch (Exception expected) {
                    rejectedPolish = true;
                }
                check(rejectedPolish, "Incomplete or refusal polish falls back to raw text");
            }
            requests.clear();
            AtomicBoolean cancelled = new AtomicBoolean(true);
            boolean rejected = false;
            try {
                DirectOpenAi.process(mocked, "test-only-key", new byte[]{1}, "minimal", true,
                        cancelled, active -> {});
            } catch (IOException expected) {
                rejected = true;
            }
            check(rejected && requests.isEmpty(), "Cancellation before upload sends nothing");
            AtomicBoolean cancelledAfterUpload = new AtomicBoolean();
            OkHttpClient cancelling = new OkHttpClient.Builder().addInterceptor(chain -> {
                requests.add(chain.request());
                cancelledAfterUpload.set(true);
                return response(chain.request(), 200, "{\"text\":\"complete raw\"}");
            }).build();
            check("complete raw".equals(DirectOpenAi.process(cancelling, "test-only-key", new byte[]{1},
                    "minimal", true, cancelledAfterUpload, active -> {})) && requests.size() == 1,
                    "Cancellation after upload prevents a polish request");
            boolean invalidTranscriptRejected = false;
            try {
                DirectOpenAi.parseTranscription("{\"text\":123}");
            } catch (DirectOpenAi.DirectError expected) {
                invalidTranscriptRejected = true;
            }
            check(invalidTranscriptRejected, "Non-text transcript is rejected");
            check("low".equals(DirectOpenAi.reasoningEffort("original"))
                    && "low".equals(DirectOpenAi.reasoningEffort("minimal"))
                    && "low".equals(DirectOpenAi.reasoningEffort("clean"))
                    && "medium".equals(DirectOpenAi.reasoningEffort("professional")),
                    "Five style reasoning tiers are preserved");
            usageChecks(testContext);
            result.putString("stream", "PASS: " + checks + " offline mocked direct-engine checks\n");
            status = Activity.RESULT_OK;
        } catch (Exception | AssertionError error) {
            result.putString("stream", "FAIL after " + checks + " checks: " + error.getClass().getSimpleName()
                    + (error instanceof AssertionError ? ": " + error.getMessage() : "") + "\n");
        }
        finish(status, result);
    }

    private static Response response(Request request, int code, String body) {
        return new Response.Builder().request(request).protocol(Protocol.HTTP_1_1).code(code).message("mock")
                .body(ResponseBody.create(body, okhttp3.MediaType.get("application/json"))).build();
    }

    private void usageChecks(Context context) throws Exception {
        ApiUsageStore usage = new ApiUsageStore(context);
        usage.reset();
        String polished = "{\"status\":\"completed\",\"model\":\"gpt-6-luna\",\"service_tier\":\"priority\","
                + "\"usage\":{\"input_tokens\":100,\"output_tokens\":20,\"total_tokens\":120,"
                + "\"input_tokens_details\":{\"cached_tokens\":10,\"cache_write_tokens\":0},"
                + "\"output_tokens_details\":{\"reasoning_tokens\":5}},"
                + "\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"status\":\"completed\","
                + "\"content\":[{\"type\":\"output_text\",\"text\":\"done\"}]}]}";
        OkHttpClient success = new OkHttpClient.Builder().addInterceptor(chain -> response(chain.request(), 200,
                chain.request().url().encodedPath().endsWith("/audio/transcriptions")
                        ? "{\"text\":\"private speech\",\"usage\":{\"type\":\"duration\",\"duration\":{\"seconds\":2.5}}}"
                        : polished)).build();
        check("done".equals(DirectOpenAi.process(success, "secret-key", new byte[]{1, 2}, "minimal", true,
                new AtomicBoolean(), active -> {}, warning -> {}, usage::record)),
                "Offline HTTP responses still produce polished text");
        ApiUsageStore.Row speech = usage.row(ApiUsageEvent.TRANSCRIBE);
        ApiUsageStore.Row edit = usage.row(ApiUsageEvent.POLISH);
        check(speech.calls == 1 && speech.success == 1 && speech.durationMillis == 2500
                && speech.costKnown == 1 && speech.costNanoUsd == 187500,
                "Duration usage applies verified GPT-Transcribe minute price");
        check(edit.calls == 1 && edit.success == 1 && edit.inputSum == 100 && edit.cachedSum == 10
                && edit.outputSum == 20 && edit.tierPriority == 1 && edit.costNanoUsd == 38200,
                "Actual priority tier and cached tokens price once, reasoning stays within output tokens");
        check(edit.durationKnown == 0 && edit.durationMillis == 0,
                "Missing response duration remains unknown instead of observed zero");
        check(usage.row(ApiUsageEvent.TRANSCRIBE).calls == 1,
                "Usage store can be reopened without losing its aggregate");
        SharedPreferences privateStore = context.getSharedPreferences("api-usage-v1", Context.MODE_PRIVATE);
        check(privateStore.getAll().size() <= 53 && privateStore.getAll().values().stream()
                .allMatch(value -> value instanceof Long),
                "Private bounded store contains numeric aggregates and catalog date only");
        check(usage.priceCatalogDate() == ApiUsageStore.PRICE_CATALOG_DATE,
                "Observed prices are tagged with the fixed rate catalog date");
        check(!privateStore.getAll().toString().contains("private speech")
                && !privateStore.getAll().toString().contains("secret-key")
                && !privateStore.getAll().toString().contains("api.openai.com"),
                "No speech, key or endpoint is persisted");

        ApiUsageEvent tokenSpeech = ApiUsageEvent.fromResponse(ApiUsageEvent.TRANSCRIBE,
                ApiUsageEvent.SUCCESS, "{\"usage\":{\"type\":\"tokens\",\"input_tokens\":10}}");
        check(tokenSpeech.inputTokens == 10 && tokenSpeech.durationMillis == null
                && tokenSpeech.estimatedNanoUsd == null,
                "Token-only transcription usage is displayed but not priced as duration");
        check(ApiUsageEvent.fromResponse(ApiUsageEvent.TRANSCRIBE, ApiUsageEvent.SUCCESS,
                "{\"model\":\"other-family\",\"usage\":{\"type\":\"duration\",\"duration\":{\"seconds\":2.5}}}")
                .estimatedNanoUsd == null,
                "Unexpected transcription response model is not priced as gpt-transcribe");
        check(ApiUsageEvent.fromResponse(ApiUsageEvent.TRANSCRIBE, ApiUsageEvent.SUCCESS,
                "{\"model\":\"gpt-transcribe\",\"usage\":{\"type\":\"duration\",\"duration\":{\"seconds\":2.5}}}")
                .estimatedNanoUsd == 187500,
                "Matching transcription response model keeps duration pricing");
        ApiUsageEvent defaultTier = ApiUsageEvent.fromResponse(ApiUsageEvent.POLISH,
                ApiUsageEvent.SUCCESS, polished.replace("\"priority\"", "\"default\""));
        check("priority".equals(defaultTier.requestedTier) && "default".equals(defaultTier.appliedTier)
                && defaultTier.estimatedNanoUsd == 19100,
                "Actual default tier overrides requested priority for pricing");
        check(ApiUsageEvent.fromResponse(ApiUsageEvent.POLISH, ApiUsageEvent.SUCCESS,
                polished.replace("\"priority\"", "\"auto\"")).estimatedNanoUsd == null,
                "Unknown applied tier never gets an invented price");
        check(ApiUsageEvent.fromResponse(ApiUsageEvent.POLISH, ApiUsageEvent.SUCCESS,
                polished.replace("\"model\":\"gpt-6-luna\"", "\"model\":\"other-family\""))
                .estimatedNanoUsd == null,
                "An unexpected response model is not priced as Luna");
        check(ApiUsageEvent.fromResponse(ApiUsageEvent.POLISH, ApiUsageEvent.SUCCESS,
                polished.replace("\"cached_tokens\":10,", ""))
                .estimatedNanoUsd == null,
                "Missing cache metadata remains unknown rather than zero");
        check(ApiUsageEvent.fromResponse(ApiUsageEvent.POLISH, ApiUsageEvent.SUCCESS,
                polished.replace("\"cache_write_tokens\":0", "\"cache_write_tokens\":1"))
                .estimatedNanoUsd == null,
                "Positive cache-write tokens need a separately verified price");
        check(ApiUsageEvent.fromResponse(ApiUsageEvent.POLISH, ApiUsageEvent.SUCCESS,
                polished.replace("\"input_tokens\":100", "\"input_tokens\":272001"))
                .estimatedNanoUsd == null,
                "Long context is outside the initial price estimate");

        OkHttpClient incomplete = new OkHttpClient.Builder().addInterceptor(chain -> response(chain.request(), 200,
                chain.request().url().encodedPath().endsWith("/audio/transcriptions")
                        ? "{\"text\":\"raw\"}" : "{\"status\":\"incomplete\",\"usage\":{\"input_tokens\":3}}"))
                .build();
        check("raw".equals(DirectOpenAi.process(incomplete, "key", new byte[]{1}, "minimal", true,
                new AtomicBoolean(), active -> {}, warning -> {}, usage::record)),
                "Incomplete polish continues to return raw transcription");
        check(usage.row(ApiUsageEvent.POLISH).error == 1 && usage.row(ApiUsageEvent.POLISH).costKnown == 1
                && usage.row(ApiUsageEvent.POLISH).calls - usage.row(ApiUsageEvent.POLISH).costKnown == 1,
                "Incomplete HTTP 200 is an observed error with unknown incremental cost");
        OkHttpClient denied = new OkHttpClient.Builder().addInterceptor(chain -> response(chain.request(), 401,
                "{\"error\":{\"message\":\"denied\"}}" )).build();
        try { DirectOpenAi.process(denied, "key", new byte[]{1}, "minimal", false,
                new AtomicBoolean(), active -> {}, warning -> {}, usage::record); }
        catch (DirectOpenAi.DirectError expected) {}
        check(usage.row(ApiUsageEvent.TRANSCRIBE).error == 1,
                "HTTP error is recorded without keeping its body");
        OkHttpClient offline = new OkHttpClient.Builder().addInterceptor(chain -> {
            throw new IOException("offline");
        }).build();
        try { DirectOpenAi.process(offline, "key", new byte[]{1}, "minimal", false,
                new AtomicBoolean(), active -> {}, warning -> {}, usage::record); }
        catch (IOException expected) {}
        check(usage.row(ApiUsageEvent.TRANSCRIBE).transportUnknown == 1,
                "A sent call without an HTTP response has unknown transport outcome");
        long beforeCancel = usage.row(ApiUsageEvent.TRANSCRIBE).calls;
        try { DirectOpenAi.process(success, "key", new byte[]{1}, "minimal", false,
                new AtomicBoolean(true), active -> {}, warning -> {}, usage::record); }
        catch (IOException expected) {}
        check(usage.row(ApiUsageEvent.TRANSCRIBE).calls == beforeCancel,
                "Cancellation before execution does not count an API attempt");
        check("private speech".equals(DirectOpenAi.process(success, "key", new byte[]{1}, "minimal", false,
                new AtomicBoolean(), active -> {}, warning -> {}, event -> {
                    throw new IllegalStateException("store unavailable");
                })), "Usage-store failure cannot break transcription");
        for (int index = 0; index < 100; index++) {
            usage.record(ApiUsageEvent.transportUnknown(ApiUsageEvent.TRANSCRIBE));
        }
        check(usage.row(ApiUsageEvent.TRANSCRIBE).calls == beforeCancel + 100
                && privateStore.getAll().size() <= 53,
                "Repeated calls grow counters without growing the private store");
        SharedPreferences.Editor rejectedEdit = (SharedPreferences.Editor) java.lang.reflect.Proxy.newProxyInstance(
                SharedPreferences.Editor.class.getClassLoader(), new Class[]{SharedPreferences.Editor.class},
                (proxy, method, args) -> {
                    if ("commit".equals(method.getName())) return false;
                    if (method.getReturnType() == SharedPreferences.Editor.class) return proxy;
                    throw new UnsupportedOperationException(method.getName());
                });
        SharedPreferences rejecting = (SharedPreferences) java.lang.reflect.Proxy.newProxyInstance(
                SharedPreferences.class.getClassLoader(), new Class[]{SharedPreferences.class},
                (proxy, method, args) -> {
                    if ("edit".equals(method.getName())) return rejectedEdit;
                    if ("getLong".equals(method.getName())) return 0L;
                    if ("contains".equals(method.getName())) return false;
                    if ("getAll".equals(method.getName())) return java.util.Collections.emptyMap();
                    throw new UnsupportedOperationException(method.getName());
                });
        ApiUsageStore failingStore = new ApiUsageStore(rejecting);
        check("private speech".equals(DirectOpenAi.process(success, "key", new byte[]{1}, "minimal", false,
                new AtomicBoolean(), active -> {}, warning -> {}, failingStore::record))
                && ApiUsageStore.persistenceUnavailable(),
                "Rejected usage commit is visible as a missing-stats warning without losing transcription");
        usage.reset();
        check(usage.row(ApiUsageEvent.TRANSCRIBE).calls == 0 && usage.row(ApiUsageEvent.POLISH).calls == 0
                && privateStore.getAll().size() == 1
                && usage.priceCatalogDate() == ApiUsageStore.PRICE_CATALOG_DATE
                && !ApiUsageStore.persistenceUnavailable(),
                "Reset clears aggregates and warning while snapshotting current rates");
        privateStore.edit().putLong("price_catalog_version", 20260101L).putLong("t_calls", 4L)
                .putLong("t_cost_known", 2L).putLong("t_cost_nano_usd", 12345L).commit();
        boolean blockedOld = false;
        try { usage.record(ApiUsageEvent.transportUnknown(ApiUsageEvent.TRANSCRIBE)); }
        catch (ApiUsageStore.CatalogMismatch expected) { blockedOld = true; }
        check(blockedOld && usage.priceCatalogMismatch() && usage.priceCatalogDate() == 20260101L
                && usage.row(ApiUsageEvent.TRANSCRIBE).calls == 4L
                && usage.row(ApiUsageEvent.TRANSCRIBE).costNanoUsd == 12345L,
                "Old catalog preserves its subtotal and blocks mixing new rates");
        privateStore.edit().remove("price_catalog_version").commit();
        boolean blockedUnversioned = false;
        try { usage.record(ApiUsageEvent.transportUnknown(ApiUsageEvent.TRANSCRIBE)); }
        catch (ApiUsageStore.CatalogMismatch expected) { blockedUnversioned = true; }
        check(blockedUnversioned && usage.priceCatalogDate() == 0L
                && usage.row(ApiUsageEvent.TRANSCRIBE).costNanoUsd == 12345L,
                "Existing unversioned totals also need explicit reset");
        usage.reset();
        check(!usage.priceCatalogMismatch() && usage.row(ApiUsageEvent.TRANSCRIBE).calls == 0,
                "Explicit reset selects current catalog and resumes aggregation");
        privateStore.edit().putString("p_calls", "corrupt-original").commit();
        boolean corruptReadBlocked = false;
        try { usage.row(ApiUsageEvent.POLISH); }
        catch (ApiUsageStore.CatalogCorrupt expected) { corruptReadBlocked = true; }
        boolean corruptWriteBlocked = false;
        try { usage.record(ApiUsageEvent.transportUnknown(ApiUsageEvent.TRANSCRIBE)); }
        catch (ApiUsageStore.CatalogCorrupt expected) { corruptWriteBlocked = true; }
        check(corruptReadBlocked && corruptWriteBlocked
                && "corrupt-original".equals(privateStore.getString("p_calls", ""))
                && !privateStore.contains("t_calls"),
                "Corrupt aggregate blocks reading and writing without replacing original values");
        check("private speech".equals(DirectOpenAi.process(success, "key", new byte[]{1}, "minimal", false,
                new AtomicBoolean(), active -> {}, warning -> {}, usage::record)),
                "Corrupt usage store cannot break transcription");
        usage.reset();
        check(!privateStore.contains("p_calls") && usage.row(ApiUsageEvent.POLISH).calls == 0
                && usage.priceCatalogDate() == ApiUsageStore.PRICE_CATALOG_DATE,
                "Only explicit reset recovers a corrupt usage store");
        check("legacy-sentinel".equals(context.getSharedPreferences("voice-settings", Context.MODE_PRIVATE)
                .getString("token-encrypted", "")), "Usage reset preserves existing engine credentials");
    }

    private void check(boolean condition, String label) {
        checks++;
        if (!condition) {
            throw new AssertionError(label);
        }
    }
}
