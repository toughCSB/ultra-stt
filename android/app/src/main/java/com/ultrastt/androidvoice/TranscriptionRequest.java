package com.ultrastt.androidvoice;

import android.os.Handler;
import android.os.Looper;

import org.json.JSONObject;

import java.util.concurrent.atomic.AtomicBoolean;

import okhttp3.Call;
import okhttp3.MediaType;
import okhttp3.MultipartBody;
import okhttp3.Request;
import okhttp3.RequestBody;
import okhttp3.Response;

final class TranscriptionRequest implements Runnable {
    interface Listener {
        void onResult(String text);
        void onError(String message);
        default void onNotice(String message) {}
    }

    private final Handler main = new Handler(Looper.getMainLooper());
    private final AtomicBoolean cancelled = new AtomicBoolean();
    private final String endpoint;
    private final String engine;
    private final String address;
    private final String token;
    private final String mode;
    private final boolean polish;
    private final byte[] wav;
    private final Listener listener;
    private final ApiUsageStore usageStore;
    private volatile Call call;
    private GeminiLive live;
    private Preferences preferences;

    static TranscriptionRequest live(GeminiLive stream, Preferences preferences, String mode,
            Listener listener, ApiUsageStore usageStore) {
        TranscriptionRequest task = new TranscriptionRequest("", mode, !Modes.QUICK.equals(mode),
                new byte[0], listener, usageStore);
        task.live = stream;
        task.preferences = preferences;
        return task;
    }

    TranscriptionRequest(String endpoint, String address, String token, String mode, boolean polish,
            byte[] wav, Listener listener) {
        this.engine = Engine.LEGACY;
        this.endpoint = Endpoint.normalize(endpoint);
        this.address = address;
        this.token = token;
        this.mode = Modes.IDS[Modes.index(mode)];
        this.polish = polish;
        this.wav = wav;
        this.listener = listener;
        this.usageStore = null;
    }

    private TranscriptionRequest(String key, String mode, boolean polish, byte[] wav, Listener listener,
            ApiUsageStore usageStore) {
        this.engine = Engine.OPENAI;
        this.endpoint = DirectOpenAi.TRANSCRIPTIONS;
        this.address = "";
        this.token = key;
        this.mode = Modes.IDS[Modes.index(mode)];
        this.polish = polish;
        this.wav = wav;
        this.listener = listener;
        this.usageStore = usageStore;
    }

    static TranscriptionRequest direct(String key, String mode, boolean polish, byte[] wav, Listener listener,
            ApiUsageStore usageStore) {
        return new TranscriptionRequest(key, mode, polish, wav, listener, usageStore);
    }

    void cancel() {
        cancelled.set(true);
        if (live != null) live.cancel();
        Call active = call;
        if (active != null) {
            active.cancel();
        }
    }

    @Override
    public void run() {
        if (Engine.OPENAI.equals(engine)) {
            runDirect();
            return;
        }
        try {
            if (cancelled.get()) {
                return;
            }
            MultipartBody body = new MultipartBody.Builder().setType(MultipartBody.FORM)
                    .addFormDataPart("model", "whisper-1")
                    .addFormDataPart("file", "voice.wav", RequestBody.create(wav, MediaType.get("audio/wav")))
                    .build();
            Request upload = new Request.Builder().url(endpoint)
                    .header("Authorization", "Bearer " + token).header("Accept", "application/json")
                    .header("x-ultra-stt-polish-style", mode)
                    .header("x-ultra-stt-polish-enabled", Boolean.toString(polish)).post(body).build();
            Call active = HttpTransport.forRecording(HttpTransport.client(endpoint, address, false), wav.length)
                    .newCall(upload);
            call = active;
            if (cancelled.get()) {
                active.cancel();
                return;
            }
            try (Response response = active.execute()) {
                int status = response.code();
                if (status == 401 || status == 403) {
                    throw new VoiceError("인증에 실패했습니다. PC 연결 정보를 다시 받아 주세요.");
                }
                if (status != 200) {
                    throw new VoiceError("서버 응답 오류 (HTTP " + status + "). PC 앱 상태를 확인해 주세요.");
                }
                JSONObject result = new JSONObject(HttpTransport.read(response.body(), 1024 * 1024));
                if (result.has("error")) {
                    throw new VoiceError("인식된 문장이 없거나 음성 처리가 실패했습니다. 한 문장을 말하고 다시 시도해 주세요.");
                }
                String text = result.optString("text", "").trim();
                if (text.isEmpty()) {
                    throw new VoiceError("인식된 문장이 없습니다. 마이크를 확인하고 다시 말해 주세요.");
                }
                main.post(() -> {
                    if (!cancelled.get()) {
                        listener.onResult(text);
                    }
                });
            }
        } catch (Exception error) {
            String message;
            if (error instanceof VoiceError) {
                message = error.getMessage();
            } else if (error instanceof java.io.InterruptedIOException) {
                message = "서버 연결 또는 음성 처리 시간이 초과됐습니다. PC와 Tailscale 연결을 확인해 주세요.";
            } else if (error instanceof javax.net.ssl.SSLException) {
                message = "안전한 HTTPS 연결을 만들지 못했습니다. 서버 주소와 기기 날짜를 확인해 주세요.";
            } else if (error instanceof java.net.UnknownHostException) {
                message = "PC 주소를 찾지 못했습니다. 앱 전용 연결 정보를 다시 받아 주세요.";
            } else {
                message = "서버에 연결하지 못했습니다. 휴대폰의 Tailscale 연결과 서버 PC를 확인해 주세요.";
            }
            main.post(() -> {
                if (!cancelled.get()) {
                    listener.onError(message);
                }
            });
        } finally {
            call = null;
        }
    }

    private void runDirect() {
        try {
            java.util.concurrent.atomic.AtomicReference<String> warning = new java.util.concurrent.atomic.AtomicReference<>();
            String result;
            if (live == null) {
                result = DirectOpenAi.process(HttpTransport.forRecording(HttpTransport.openAiClient(), wav.length), token, wav, mode, polish,
                        cancelled, active -> call = active, warning::set, usageStore::record);
            } else {
                String raw = live.finish();
                if (cancelled.get()) return;
                result = raw;
                if (polish) {
                    try {
                        String key = preferences.openAiKey();
                        if (key.isEmpty()) throw new java.security.GeneralSecurityException();
                        result = DirectOpenAi.polishTranscript(HttpTransport.openAiClient(), key, raw, mode, true,
                                cancelled, active -> call = active, warning::set, usageStore::record);
                    } catch (java.security.GeneralSecurityException error) {
                        warning.set("OpenAI 키를 확인해 주세요. 전사 원문을 입력합니다.");
                    }
                }
            }
            String text = result;
            main.post(() -> {
                if (!cancelled.get()) {
                    if (warning.get() != null) {
                        listener.onNotice(warning.get());
                    }
                    listener.onResult(text);
                }
            });
        } catch (Exception error) {
            String message = live != null ? (error instanceof java.io.IOException ? error.getMessage() : "Google 전사를 마치지 못했습니다.")
                    : error instanceof DirectOpenAi.DirectError ? error.getMessage()
                    : error instanceof java.io.InterruptedIOException
                    ? "OpenAI 음성 처리 시간이 초과됐습니다. 다시 시도해 주세요."
                    : "OpenAI에 연결하거나 응답을 읽지 못했습니다. 네트워크를 확인해 주세요.";
            main.post(() -> {
                if (!cancelled.get()) {
                    listener.onError(message);
                }
            });
        } finally {
            call = null;
        }
    }

    private static final class VoiceError extends Exception {
        VoiceError(String message) {
            super(message);
        }
    }
}
