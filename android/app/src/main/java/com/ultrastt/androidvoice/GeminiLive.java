package com.ultrastt.androidvoice;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.IOException;
import java.util.Arrays;
import java.util.Base64;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;
import okio.ByteString;

/**
 * One recording, sent to Google as a chain of short verbatim turns.
 *
 * <p>Google ends a turn by itself after a few minutes, closes a connection after ten and drops
 * senders that run far ahead of real time. So a turn is closed at a pause every half minute, its
 * text is kept, and only audio without confirmed text is sent again after a failure. A recording
 * never yields a silently shortened text. The desktop app follows the same rules.
 */
final class GeminiLive {
    private static final String URL = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
    /** An unanswered ping ends the connection, so a dead network is noticed within six seconds. */
    private static final OkHttpClient CLIENT = new OkHttpClient.Builder()
            .followRedirects(false).followSslRedirects(false).retryOnConnectionFailure(false)
            .connectTimeout(10, TimeUnit.SECONDS).pingInterval(3, TimeUnit.SECONDS).build();
    static final int IDLE_STOP_SECONDS = 30;
    /** Shorter turns are left unanswered unless they are the first of their connection. */
    private static final int SHORT = 3 * LiveSpeech.SECOND / 2;
    private static final int ATTEMPTS = 4;

    // Measured limits of the service. Changed by tests only.
    String url = URL;
    /** Bytes after which a turn ends at the next pause. */
    int turnBytes = 30 * LiveSpeech.SECOND;
    long connectionMillis = 300_000;
    /** Speed for audio that is behind, as a multiple of real time. */
    int catchUp = 3;
    long confirmMillis = 6000;
    /** Google does not answer a silent turn. */
    long silentMillis = 3000;
    long retryMillis = 500;

    private final boolean direct;
    private final Runnable onSilence;
    private final LinkedBlockingQueue<Event> events = new LinkedBlockingQueue<>();
    private final CountDownLatch done = new CountDownLatch(1);
    private Thread worker;
    private volatile WebSocket socket;
    private volatile String failure;
    private volatile long recorded;

    // Only the worker uses the fields below.
    private String key;
    /** Audio without confirmed text, from the start of the current turn. */
    private byte[] pcm = new byte[60 * LiveSpeech.SECOND];
    private int size;
    private boolean ended;
    private final StringBuilder text = new StringBuilder();
    private long confirmed;
    /** Speech level of the last turn with text. */
    private double voice;
    /** Start of the turn that was sent again because its answer was doubtful. Once is enough. */
    private long repeated = -1;
    /** Google announced the end of this connection. */
    private boolean leaving;
    private int quiet;
    private boolean silenceReported;

    /**
     * @param direct    typed as recognized, without an AI editor afterwards
     * @param onSilence runs once, on a background thread, after a while without speech
     */
    GeminiLive(boolean direct, Runnable onSilence) {
        this.direct = direct;
        this.onSilence = onSilence;
    }

    static boolean checkConnection(String key) {
        if (!Engine.validGoogleKeyFormat(key)) return false;
        GeminiLive session = new GeminiLive(true, null);
        session.key = key;
        try {
            session.open();
            return true;
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
            return false;
        } catch (IOException | RuntimeException error) {
            return false;
        } finally {
            session.close();
        }
    }

    synchronized void connect(String key) {
        if (worker != null || done.getCount() == 0) return;
        this.key = key;
        // The microphone must not wait for DNS or TLS.
        worker = new Thread(this::run, "gemini-live");
        worker.start();
    }

    void audio(short[] samples, int count) {
        if (count <= 0 || done.getCount() == 0) return;
        byte[] bytes = new byte[count * 2];
        for (int i = 0; i < count; i++) {
            bytes[2 * i] = (byte) samples[i];
            bytes[2 * i + 1] = (byte) (samples[i] >> 8);
        }
        recorded += bytes.length;
        events.add(new Event(null, bytes, null, null));
    }

    /** Waits for the text of everything recorded. After an outage unconfirmed audio is sent again. */
    String finish() throws Exception {
        events.add(Event.END);
        if (!done.await(45 + recorded / LiveSpeech.SECOND / 2, TimeUnit.SECONDS)) {
            cancel();
            throw new IOException("Google 전사 시간이 초과됐습니다.");
        }
        if (failure != null) throw new IOException(failure);
        String result = (direct ? LiveSpeech.tidy(text.toString()) : text.toString()).trim();
        if (result.isEmpty()) throw new IOException("인식된 음성이 없습니다.");
        return result;
    }

    synchronized void cancel() {
        if (done.getCount() == 0) return;
        failure = "음성 입력을 취소했습니다.";
        done.countDown();
        if (worker != null) worker.interrupt();
        close();
    }

    private void run() {
        String problem = null;
        try {
            record();
        } catch (InterruptedException cancelled) {
            problem = "음성 입력을 취소했습니다.";
        } catch (IOException error) {
            problem = error.getMessage();
        } catch (Exception | OutOfMemoryError error) {
            problem = "Google 응답을 확인할 수 없습니다.";
        }
        synchronized (this) {
            if (done.getCount() != 0) {
                failure = problem;
                done.countDown();
            }
        }
        close();
    }

    private void record() throws Exception {
        int failures = 0;
        int late = 0;
        while (true) {
            while (take(events.poll()) != null) {
                // Audio that arrived without a connection. Messages of old connections are dropped.
            }
            if (ended && size == 0) return;
            long before = confirmed;
            try {
                connection();
                failures = 0;
            } catch (Refused error) {
                throw error;
            } catch (IOException error) {
                if (confirmed > before) {
                    failures = 0;
                    late = 0;
                }
                failures++;
                if (ended && ++late >= ATTEMPTS) throw error;
                // The first retry is immediate. The end of the recording cuts a longer wait short.
                if (failures > 1) {
                    long until = now() + Math.min(5000, retryMillis << Math.min(4, failures - 2));
                    boolean wasEnded = ended;
                    while (now() < until && ended == wasEnded) {
                        take(events.poll(Math.max(1, until - now()), TimeUnit.MILLISECONDS));
                    }
                }
            } finally {
                close();
            }
        }
    }

    /** Sends turns over one connection until the recording is complete or a new one is due. */
    private void connection() throws Exception {
        open();
        long opened = now();
        long from = confirmed;
        leaving = false;
        while (turn(confirmed == from) && !(ended && size == 0) && !leaving
                && now() - opened < connectionMillis) {
            // The next turn uses the same connection.
        }
    }

    private void open() throws IOException, InterruptedException {
        socket = CLIENT.newWebSocket(new Request.Builder().url(url).header("x-goog-api-key", key).build(),
                new Listener());
        long deadline = now() + 12_000;
        while (now() < deadline) {
            JSONObject message = next(deadline);
            if (message != null && message.has("setupComplete")) return;
        }
        throw new IOException("Gemini 연결이 지연되고 있습니다. 네트워크를 확인해 주세요.");
    }

    /**
     * One turn. Its audio leaves the buffer only together with its text.
     *
     * @return whether the connection can carry another turn
     */
    private boolean turn(boolean first) throws Exception {
        send("{\"realtimeInput\":{\"activityStart\":{}}}");
        long started = now();
        int sent = 0;
        LiveSpeech.TurnText heard = new LiveSpeech.TurnText();
        // Set once the turn is closed; the wait for its text ends then.
        long deadline = 0;
        boolean answered = false;
        long lastMessage = 0;
        while (true) {
            if (deadline == 0) {
                boolean last = ended && sent == size;
                int target = leaving ? turnBytes / 3 : turnBytes;
                // Without recognized speech there is nothing to secure yet.
                if (!heard.heard()) target = target * 5 / 2;
                if (last || LiveSpeech.turnIsOver(pcm, sent, target)) {
                    if (last && !heard.heard() && LiveSpeech.isSilence(pcm, sent, voice)) {
                        confirm(sent, "");
                        return false;
                    }
                    if (last && !first && sent < SHORT) return false;
                    send("{\"realtimeInput\":{\"activityEnd\":{}}}");
                    // The second wait is long enough for a missing pong to reveal a dead network.
                    deadline = now() + (heard.heard() ? confirmMillis
                            : repeated == confirmed ? silentMillis * 2 + 500 : silentMillis);
                }
            }
            boolean ready = deadline == 0 && (size - sent >= LiveSpeech.FRAME || ended && size > sent);
            long due = started + Math.max(0, sent - 2L * LiveSpeech.SECOND) * 1000 / (LiveSpeech.SECOND * (long) catchUp);
            JSONObject message = next(deadline != 0 ? deadline : ready ? due : now() + 1000);
            if (message != null) {
                leaving |= message.has("goAway");
                JSONObject content = message.optJSONObject("serverContent");
                if (content == null) content = new JSONObject();
                if (content.optBoolean("interrupted")) throw new IOException("Google 음성 처리가 중단됐습니다.");
                JSONObject interim = content.optJSONObject("interimInputTranscription");
                if (interim != null && interim.has("text")) heard.interim(interim.getString("text"));
                JSONObject input = content.optJSONObject("inputTranscription");
                if (input != null && input.has("text")) heard.confirm(input.getString("text"));
                if (heard.grew()) {
                    quiet = 0;
                    if (deadline != 0 && !answered) deadline = now() + confirmMillis;
                }
                // Updates only flow steadily once speech has been recognized.
                lastMessage = heard.heard() ? now() : 0;
                if (content.optBoolean("generationComplete") || content.optBoolean("turnComplete")) {
                    if (deadline != 0) {
                        answered = true;
                    } else if (heard.heard()) {
                        // Google closed the turn early and ignores what follows.
                        turnBytes = Math.max(5 * LiveSpeech.SECOND, turnBytes / 2);
                        throw new IOException("Google이 발화를 먼저 마쳤습니다. 다시 시도해 주세요.");
                    }
                }
                if (answered) {
                    if (heard.settled()) {
                        confirm(sent, heard.text());
                        return true;
                    }
                    // The order of text and completion is not guaranteed.
                    deadline = now() + silentMillis / 2;
                }
            } else if (deadline != 0) {
                if (now() < deadline) continue;
                // Sounds without text and text without confirmation get one more try. Then the
                // first count as noise and the second is taken as last reported.
                boolean doubtful = heard.heard() ? !answered : !LiveSpeech.isSilence(pcm, sent, voice);
                if (doubtful && repeated != confirmed) {
                    repeated = confirmed;
                    throw new IOException("Google이 음성에 응답하지 않습니다. 다시 시도해 주세요.");
                }
                confirm(sent, heard.text());
                return false;
            } else if (ready && size > sent && now() >= due) {
                if (lastMessage != 0 && now() - lastMessage > 10_000) {
                    throw new IOException("Google 응답이 멈췄습니다. 네트워크를 확인해 주세요.");
                }
                int end = Math.min(sent + LiveSpeech.FRAME, size);
                watchSilence(sent, end);
                send("{\"realtimeInput\":{\"audio\":{\"mimeType\":\"audio/pcm;rate=16000\",\"data\":\""
                        + Base64.getEncoder().encodeToString(Arrays.copyOfRange(pcm, sent, end)) + "\"}}}");
                sent = end;
            }
        }
    }

    private void watchSilence(int from, int to) {
        if (size - from >= 2 * LiveSpeech.SECOND) {
            quiet = 0;
            return;
        }
        for (double level : LiveSpeech.ticks(pcm, from, to)) {
            quiet = level > LiveSpeech.LOUD ? 0 : quiet + LiveSpeech.SECOND / 50;
        }
        if (direct && onSilence != null && !silenceReported && !ended
                && quiet >= IDLE_STOP_SECONDS * LiveSpeech.SECOND) {
            silenceReported = true;
            onSilence.run();
        }
    }

    private void confirm(int sent, String turn) {
        if (!turn.isEmpty()) {
            if (text.length() > 0) text.append(' ');
            text.append(turn);
            voice = LiveSpeech.voiceLevel(pcm, 0, sent);
        }
        System.arraycopy(pcm, sent, pcm, 0, size - sent);
        size -= sent;
        confirmed += sent;
    }

    /** The next message of this connection, or null at the deadline or when audio arrived. */
    private JSONObject next(long deadline) throws IOException, InterruptedException {
        Event event = take(events.poll(Math.max(0, deadline - now()), TimeUnit.MILLISECONDS));
        if (event == null || event.from == null || event.from != socket) return null;
        if (event.problem != null) throw event.problem;
        try {
            JSONObject message = new JSONObject(event.message);
            if (message.has("error")) throw new IOException("Google이 세션을 종료했습니다. 키와 사용 한도를 확인해 주세요.");
            return message;
        } catch (org.json.JSONException error) {
            throw new IOException("Google 응답을 확인할 수 없습니다.");
        }
    }

    private Event take(Event event) {
        if (event == Event.END) {
            ended = true;
        } else if (event != null && event.audio != null && !ended) {
            if (size + event.audio.length > pcm.length) pcm = Arrays.copyOf(pcm, pcm.length * 2);
            System.arraycopy(event.audio, 0, pcm, size, event.audio.length);
            size += event.audio.length;
        }
        return event;
    }

    private void send(String message) throws IOException {
        WebSocket active = socket;
        if (active == null || active.queueSize() > 1024 * 1024 || !active.send(message)) {
            throw new IOException("Google로 음성을 보내지 못했습니다. 연결 상태를 확인해 주세요.");
        }
    }

    private void close() {
        WebSocket active = socket;
        socket = null;
        if (active != null && !active.close(1000, null)) active.cancel();
    }

    private static long now() {
        return System.nanoTime() / 1_000_000;
    }

    /** SMART mode is not used: it executes dictated phrases such as "지워 주세요" as edits. */
    static String setup() throws org.json.JSONException {
        return new JSONObject().put("setup", new JSONObject()
                .put("model", "models/gemini-transcribe-live-1")
                .put("generationConfig", new JSONObject().put("responseModalities", new JSONArray().put("TEXT")))
                .put("realtimeInputConfig", new JSONObject().put("automaticActivityDetection", new JSONObject().put("disabled", true)))
                .put("inputAudioTranscription", new JSONObject().put("languageCodes", new JSONArray().put("ko-KR"))
                        .put("mode", "VERBATIM"))).toString();
    }

    private final class Listener extends WebSocketListener {
        @Override public void onOpen(WebSocket ws, Response response) {
            try {
                ws.send(setup());
            } catch (org.json.JSONException error) {
                problem(ws, new IOException("Gemini 초기화에 실패했습니다."));
            }
        }

        @Override public void onMessage(WebSocket ws, String message) {
            events.add(new Event(ws, null, message, null));
        }

        @Override public void onMessage(WebSocket ws, ByteString bytes) {
            onMessage(ws, bytes.utf8());
        }

        @Override public void onFailure(WebSocket ws, Throwable error, Response response) {
            int status = response == null ? 0 : response.code();
            problem(ws, status == 400 || status == 401 || status == 403
                    ? new Refused() : new IOException("Gemini에 연결할 수 없습니다. 네트워크와 Google 키를 확인해 주세요."));
        }

        @Override public void onClosing(WebSocket ws, int code, String reason) {
            android.util.Log.w("GeminiLive", "closed " + code);
            problem(ws, reason.contains("API key") ? new Refused() : new IOException("Gemini 연결이 종료됐습니다. (" + code + ")"));
        }

        private void problem(WebSocket ws, IOException problem) {
            events.add(new Event(ws, null, null, problem));
        }
    }

    /** Google does not accept the key, so trying again is pointless. */
    private static final class Refused extends IOException {
        Refused() {
            super("Google이 키를 거부했습니다. 앱 설정에서 키를 확인해 주세요.");
        }
    }

    private static final class Event {
        static final Event END = new Event(null, null, null, null);
        final WebSocket from;
        final byte[] audio;
        final String message;
        final IOException problem;

        Event(WebSocket from, byte[] audio, String message, IOException problem) {
            this.from = from;
            this.audio = audio;
            this.message = message;
            this.problem = problem;
        }
    }
}
