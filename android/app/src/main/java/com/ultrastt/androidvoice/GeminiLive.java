package com.ultrastt.androidvoice;

import android.util.Base64;
import org.json.JSONObject;
import org.json.JSONArray;

import java.io.IOException;
import java.util.ArrayDeque;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okio.ByteString;

/** A single bounded Google turn. Only the finalized transcript may leave this class. */
final class GeminiLive extends WebSocketListener {
    private static final String URL = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
    private static final OkHttpClient CLIENT = new OkHttpClient.Builder()
            .followRedirects(false).followSslRedirects(false).retryOnConnectionFailure(false)
            .connectTimeout(10, TimeUnit.SECONDS).pingInterval(20, TimeUnit.SECONDS).build();
    private final boolean smart;
    private final boolean probe;
    private final CountDownLatch done = new CountDownLatch(1);
    private final ArrayDeque<String> pending = new ArrayDeque<>();
    private final StringBuilder transcript = new StringBuilder();
    private WebSocket socket;
    private boolean ready;
    private boolean ending;
    private boolean endSent;
    private String failure;
    private long queuedBytes;

    GeminiLive(boolean smart) { this(smart, false); }

    private GeminiLive(boolean smart, boolean probe) {
        this.smart = smart;
        this.probe = probe;
    }

    static boolean checkConnection(String key) {
        if (!Engine.validGoogleKeyFormat(key)) return false;
        GeminiLive session = new GeminiLive(true, true);
        try {
            session.connect(key);
            return session.done.await(12, TimeUnit.SECONDS) && session.ready && session.failure == null;
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
            return false;
        } catch (RuntimeException error) {
            return false;
        } finally {
            session.cancel();
        }
    }

    synchronized void connect(String key) {
        if (socket != null || done.getCount() == 0) return;
        socket = CLIENT.newWebSocket(new Request.Builder().url(URL).header("x-goog-api-key", key).build(), this);
    }

    static String setup(boolean smart) throws Exception {
        return new JSONObject().put("setup", new JSONObject()
                .put("model", "models/gemini-transcribe-live-1")
                .put("generationConfig", new JSONObject().put("responseModalities", new JSONArray().put("TEXT")))
                .put("realtimeInputConfig", new JSONObject().put("automaticActivityDetection", new JSONObject().put("disabled", true)))
                .put("inputAudioTranscription", new JSONObject().put("languageCodes", new JSONArray().put("ko-KR"))
                        .put("mode", smart ? "SMART" : "VERBATIM"))).toString();
    }

    @Override public synchronized void onOpen(WebSocket ws, Response response) {
        try { send(setup(smart)); } catch (Exception e) { fail("Gemini 초기화에 실패했습니다."); }
    }

    private void send(String message) {
        if (done.getCount() != 0 && (socket == null || socket.queueSize() > 1024 * 1024 || !socket.send(message))) {
            fail("Google로 음성을 보내지 못했습니다. 연결 상태를 확인해 주세요.");
        }
    }

    synchronized void audio(short[] pcm, int samples) {
        if (ending || done.getCount() == 0 || samples <= 0) return;
        byte[] bytes = new byte[samples * 2];
        for (int i = 0; i < samples; i++) {
            bytes[2 * i] = (byte)pcm[i];
            bytes[2 * i + 1] = (byte)(pcm[i] >> 8);
        }
        String frame = "{\"realtimeInput\":{\"audio\":{\"mimeType\":\"audio/pcm;rate=16000\",\"data\":\""
                + Base64.encodeToString(bytes, Base64.NO_WRAP) + "\"}}}";
        if (ready) {
            send(frame);
        } else if ((queuedBytes += bytes.length) <= 32000 * 12) {
            pending.addLast(frame);
        } else {
            fail("Gemini 연결이 지연되고 있습니다. 네트워크를 확인해 주세요.");
        }
    }

    @Override public void onMessage(WebSocket ws, ByteString bytes) { onMessage(ws, bytes.utf8()); }

    @Override public synchronized void onMessage(WebSocket ws, String text) {
        if (done.getCount() == 0) return;
        try {
            JSONObject msg = new JSONObject(text);
            if (msg.has("error") || msg.has("goAway")) {
                fail("Google이 세션을 종료했습니다. 키와 사용 한도를 확인해 주세요.");
            } else if (msg.has("setupComplete") && !ready) {
                ready = true;
                if (probe) {
                    done.countDown();
                    socket.close(1000, null);
                    return;
                }
                send("{\"realtimeInput\":{\"activityStart\":{}}}");
                while (!pending.isEmpty()) send(pending.removeFirst());
                if (ending) sendEnd();
            } else {
                JSONObject content = msg.optJSONObject("serverContent");
                if (content == null) return;
                if (content.optBoolean("interrupted")) { fail("Google 음성 처리가 중단됐습니다."); return; }
                JSONObject input = content.optJSONObject("inputTranscription");
                if (input != null && input.has("text")) {
                    if (smart) transcript.setLength(0);
                    transcript.append(input.getString("text"));
                    if (transcript.length() > 200000) { fail("전사 결과가 너무 깁니다."); return; }
                }
                if (content.optBoolean("turnComplete") || content.optBoolean("generationComplete")) {
                    if (!endSent) { fail("녹음 종료 전에 Google 연결이 종료됐습니다."); return; }
                    if (transcript.toString().trim().isEmpty()) { fail("인식된 음성이 없습니다."); return; }
                    done.countDown();
                    socket.close(1000, null);
                }
            }
        } catch (Exception e) { fail("Google 응답을 확인할 수 없습니다."); }
    }

    @Override public void onFailure(WebSocket ws, Throwable error, Response response) {
        fail("Gemini에 연결할 수 없습니다. 네트워크와 Google 키를 확인해 주세요.");
    }
    @Override public void onClosing(WebSocket ws, int code, String reason) { fail("Gemini 연결이 종료됐습니다."); }

    private synchronized void fail(String message) {
        if (done.getCount() == 0) return;
        failure = message;
        pending.clear();
        done.countDown();
        if (socket != null) socket.cancel();
    }

    private void sendEnd() {
        if (endSent) return;
        endSent = true;
        send("{\"realtimeInput\":{\"activityEnd\":{}}}");
    }

    String finish() throws Exception {
        synchronized (this) {
            ending = true;
            if (ready && done.getCount() != 0) sendEnd();
        }
        if (!done.await(45, TimeUnit.SECONDS)) fail("Google 전사 시간이 초과됐습니다.");
        synchronized (this) {
            if (failure != null) throw new IOException(failure);
            return transcript.toString().trim();
        }
    }

    void cancel() { fail("음성 입력을 취소했습니다."); }
}
