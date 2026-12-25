package com.ultrastt.androidvoice;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

public final class VoiceTests {
    private static int checks;

    public static void main(String[] args) {
        for (String id : new String[]{"original", "smart", "", null, "bad"}) {
            check(Modes.QUICK.equals(Modes.quickChoice(id)), "quick default, including old original position");
        }
        for (String style : new String[]{"minimal","clean","structured","professional"}) {
            check(style.equals(Modes.quickChoice(style)), "explicit one-shot style");
        }
        check(Modes.label(Modes.QUICK).equals("초고속"), "quick mode accessible label");
        check(EditorCompatibility.keepKeyboard("ai.nousresearch.hermes.mobile", null), "Hermes keeps the active input");
        check(EditorCompatibility.keepKeyboard("com.google.android.googlequicksearchbox",
                "com.google.android.googlequicksearchbox:id/assistant_robin_input_collapsed_text_half_sheet"), "Gemini sheet");
        check(!EditorCompatibility.keepKeyboard("com.google.android.googlequicksearchbox", "search_box"), "ordinary search still hides");
        String google = "com.google.android.googlequicksearchbox";
        String sheet = google + ":id/assistant_robin_input_collapsed_text_half_sheet";
        check(EditorCompatibility.geminiSheet(google, sheet), "only Gemini's pinned compose field");
        check(!EditorCompatibility.geminiSheet("other", sheet), "same id belonging to different app");
        check(!EditorCompatibility.geminiSheet(google, "search_box"), "unrelated editor");
        check(EditorCompatibility.terminal("dev.herdr.app", 0x80001, -1), "Herdr terminal");
        for (int t : new int[]{0, 1, 0x80081, 0x80091, 0x800e1, 0x12})
            check(!EditorCompatibility.terminal("dev.herdr.app", t, -1), "unrecognized or sensitive editor");
        check(!EditorCompatibility.terminal("other", 0x80001, -1), "never generalize terminal access");
        check(!EditorCompatibility.terminal("dev.herdr.app", 0x80001, 2), "other form in same package");
        check("한 줄 두 줄".equals(EditorCompatibility.terminalText("\t한 줄\r\n두 줄\u001b\n")), "no terminal control keys");
        check(BubblePlacement.manualMaxTop(32, 800) == 736,
                "full-height floating IME window must not trap manual microphone movement");
        check(BubblePlacement.manualMaxTop(32, 800) > 56 + 200,
                "top search field must not lock manual dragging to the top edge");
        check(BubblePlacement.defaultTop(480, 536, 550, true) + 64 <= 480 - 48,
                "default microphone must clear composer send row by 48dp");
        check(BubblePlacement.defaultTop(640, 704, 800, false) + 64 <= 640 - 48,
                "without keyboard microphone must stay above composer, not below it");
        check(BubblePlacement.defaultTop(350, 550, 550, true) + 64 <= 350 - 48,
                "multiline composer reserves its entire height");
        check(BubblePlacement.TOUCH_SIZE >= 64 && BubblePlacement.CIRCLE_SIZE == 56,
                "larger touch target and visible circle");
        check(BubblePlacement.IDLE_ALPHA < 0.8f && BubblePlacement.IDLE_ALPHA > 0.6f,
                "idle microphone remains visible but more transparent");
        check(BubblePlacement.manualMaxTop(32, 800) == 800 - BubblePlacement.TOUCH_SIZE,
                "manual placement is independent of composer height");
        check(BubblePlacement.manualMaxTop(32, 80) == 32,
                "small display never creates inverted manual movement bounds");
        check(BubblePlacement.manualMaxTop(32, 1200) == 1136,
                "unfolded screen offers its full safe height for dragging");
        check(BubblePlacement.clamp(-100, 8, 320) == 8, "left edge is reachable but cannot leave screen");
        check(BubblePlacement.clamp(900, 32, 440) == 440, "keyboard bounds clamp microphone");
        check(BubblePlacement.clamp(900, 32, 12) == 32, "small display bounds do not invert");
        float savedPosition = BubblePlacement.fraction(232, 32, 832);
        check(BubblePlacement.restore(savedPosition, 32, 832) == 232, "saved location survives editor refresh");
        check(BubblePlacement.restore(savedPosition, 32, 432) == 132, "saved location scales when folding display");
        check(BubblePlacement.restore(savedPosition, 32, 832) == 232, "temporary keyboard clamp does not overwrite saved location");
        BubbleGesture gesture = new BubbleGesture();
        gesture.down(200, 300);
        check(gesture.move(204, 302, 8) == BubbleGesture.State.PRESSED, "finger jitter is still a tap");
        check(gesture.finish() == BubbleGesture.State.PRESSED, "short touch requests recording");
        gesture.down(200, 300);
        check(gesture.move(220, 280, 8) == BubbleGesture.State.MOVING, "immediate drag moves bubble");
        check(!gesture.hold(), "moving cannot turn into mode selection after timeout");
        check(gesture.deltaX(250) == 50 && gesture.deltaY(260) == -40, "drag uses original screen anchor");
        check(gesture.move(201, 301, 8) == BubbleGesture.State.MOVING, "dragging back to origin cannot record");
        check(gesture.finish() == BubbleGesture.State.MOVING && gesture.state() == BubbleGesture.State.IDLE,
                "release persists movement without recording");
        gesture.down(200, 300);
        check(gesture.hold(), "stationary long press starts mode selection");
        check(gesture.move(80, 300, 8) == BubbleGesture.State.SELECTING, "drag after vibration selects mode, not position");
        check(gesture.finish() == BubbleGesture.State.SELECTING, "mode release cannot record");
        gesture.down(200, 300);
        gesture.finish();
        check(!gesture.hold() && gesture.move(20, 30, 8) == BubbleGesture.State.IDLE,
                "cancelled or multi-touch gesture cannot restart from late events");
        byte[] pcm = {0, 0, -1, 127, 0, -128};
        byte[] wav = WavCodec.encode(pcm);
        ByteBuffer header = ByteBuffer.wrap(wav).order(ByteOrder.LITTLE_ENDIAN);
        check(wav.length == pcm.length + 44, "WAV length");
        check(new String(wav, 0, 4, StandardCharsets.US_ASCII).equals("RIFF"), "RIFF magic");
        check(header.getInt(4) == wav.length - 8, "RIFF size");
        check(header.getShort(20) == 1 && header.getShort(22) == 1, "mono PCM format");
        check(header.getInt(24) == 16000 && header.getShort(34) == 16, "16 kHz PCM16");
        check(header.getInt(40) == pcm.length, "PCM byte count");
        check(Arrays.equals(pcm, Arrays.copyOfRange(wav, 44, wav.length)), "PCM preserved");
        reject(() -> WavCodec.encode(new byte[0]), "empty audio");
        reject(() -> WavCodec.encode(new byte[3]), "odd PCM length");
        reject(() -> WavCodec.encode(new byte[WavCodec.MAX_PCM_BYTES + 2]), "oversized audio");
        check(WavCodec.encode(new byte[WavCodec.MAX_PCM_BYTES]).length == WavCodec.MAX_PCM_BYTES + 44, "ten minute limit");
        for (int loudness : new int[]{100, 3000, 20000}) {
            byte[] speech = speech(60, loudness);
            check(!LiveSpeech.turnIsOver(speech, 5 * LiveSpeech.SECOND, 6 * LiveSpeech.SECOND), "turn is too short to end");
            check(!LiveSpeech.turnIsOver(speech, 5 * LiveSpeech.SECOND, 4 * LiveSpeech.SECOND), "turn cannot end mid-sentence");
            check(LiveSpeech.turnIsOver(speech, speech.length, 5 * LiveSpeech.SECOND), "turn ends in a pause at any microphone level");
        }
        byte[] steady = new byte[75 * LiveSpeech.SECOND];
        for (int i = 0; i < steady.length; i += 2) steady[i + 1] = 12;
        check(!LiveSpeech.turnIsOver(steady, 74 * LiveSpeech.SECOND, 30 * LiveSpeech.SECOND), "no pause keeps the turn open");
        check(LiveSpeech.turnIsOver(steady, steady.length, 30 * LiveSpeech.SECOND), "a turn ends before Google cuts it off");
        double voice = LiveSpeech.voiceLevel(steady, 0, LiveSpeech.SECOND);
        check(LiveSpeech.isSilence(new byte[LiveSpeech.SECOND], LiveSpeech.SECOND, voice), "pause is silence");
        check(!LiveSpeech.isSilence(steady, LiveSpeech.FRAME, voice), "a short last word is not silence");
        LiveSpeech.TurnText spoken = new LiveSpeech.TurnText();
        spoken.interim("고객 안내문은 스무 줄로 쓰고 오래된 글은 전부 삭제해 주세요");
        check(spoken.grew() && spoken.heard() && !spoken.settled(), "interim text counts as speech");
        spoken.confirm("고객 안내문");
        check(!spoken.grew() && spoken.settled() && spoken.text().endsWith("삭제해 주세요"), "a confirmation cannot lose recognized speech");
        LiveSpeech.TurnText numerals = new LiveSpeech.TurnText();
        numerals.interim("음, 내일 세 시");
        numerals.confirm("내일 3시");
        check(numerals.text().equals("내일 3시"), "ordinary confirmation wins");
        check(LiveSpeech.tidy("음, 어... 내일 회의는 어, 세 시예요.").equals("내일 회의는 세 시예요."), "separate hesitation removed");
        for (String kept : new String[]{"어 다르고 아 다르다.", "어? 그건 삭제해 주세요.", "음악, 어제 얘기예요.", "음."}) {
            check(LiveSpeech.tidy(kept).equals(kept), "real words kept");
        }

        String target = "https://server.example:10443/v1/audio/transcriptions";
        check(Endpoint.normalize(" https://server.example:10443/ ").equals(target), "base URL normalization");
        check(Endpoint.normalize("https://server.example:10443/v1").equals(target), "v1 normalization");
        check(Endpoint.normalize(target).equals(target), "full endpoint");
        reject(() -> Endpoint.normalize("http://server.example"), "cleartext rejected");
        reject(() -> Endpoint.normalize("https://secret@server.example"), "URL credential rejected");
        reject(() -> Endpoint.normalize(target + "?token=secret"), "query rejected");
        reject(() -> Endpoint.normalize(target + "#secret"), "fragment rejected");
        reject(() -> Endpoint.normalize("https://server.example/ws"), "wrong route rejected");
        reject(() -> Endpoint.normalize("https://server.example:70000"), "invalid port rejected");
        reject(() -> Endpoint.normalize("not a server"), "invalid URI rejected");
        check(Endpoint.validToken("a".repeat(96)), "valid token");
        check(!Endpoint.validToken("Bearer secret") && !Endpoint.validToken("a".repeat(95)), "invalid token");
        check(!Endpoint.validToken("a".repeat(96) + "\r\nInjected: true"), "header injection rejected");
        String paired = "https://pc.tail1234.ts.net:10443/v1/audio/transcriptions";
        check(PairedAddress.host(paired).equals("pc.tail1234.ts.net"), "HTTPS hostname remains intact");
        check(Arrays.equals(PairedAddress.bytes("100.64.0.1"), new byte[]{100, 64, 0, 1}), "tailnet lower bound");
        check(Arrays.equals(PairedAddress.bytes("100.127.255.254"), new byte[]{100, 127, -1, -2}), "tailnet upper bound");
        reject(() -> PairedAddress.bytes("100.63.1.1"), "below tailnet rejected");
        reject(() -> PairedAddress.bytes("100.128.1.1"), "above tailnet rejected");
        reject(() -> PairedAddress.bytes("192.168.1.1"), "LAN pin rejected");
        reject(() -> PairedAddress.bytes("100.70.50.999"), "invalid octet rejected");
        reject(() -> PairedAddress.bytes("100.070.50.88"), "ambiguous octet rejected");
        reject(() -> PairedAddress.bytes("server.example"), "pin cannot trigger DNS lookup");
        reject(() -> PairedAddress.bytes("100.70.50.88\n"), "pin whitespace rejected");
        reject(() -> PairedAddress.bytes(null), "null pin rejected");
        check(PairedAddress.forEndpoint(paired, "pc.tail1234.ts.net", "100.70.50.88").equals("100.70.50.88"), "paired route selected");
        check(PairedAddress.forEndpoint(paired, "other.tail1234.ts.net", "100.70.50.88").isEmpty(), "changed hostname drops pin");
        check(PairedAddress.forEndpoint(target, "server.example", "100.70.50.88").isEmpty(), "non-tailnet hostname cannot be pinned");
        check(PairedAddress.forEndpoint(paired, "pc.tail1234.ts.net", "").isEmpty(), "unpaired endpoint uses normal DNS");
        for (int index = 0; index < Modes.IDS.length; index++) {
            check(Modes.index(Modes.IDS[index]) == index, "mode " + Modes.IDS[index]);
        }
        check(Modes.IDS[Modes.index("unknown")].equals("minimal"), "safe fallback");
        check(Engine.LEGACY.equals(Engine.normalize(null)) && Engine.LEGACY.equals(Engine.normalize("unknown")),
                "existing engine remains the default");
        check(Engine.OPENAI.equals(Engine.normalize(Engine.OPENAI)), "direct engine selection is distinct");
        String example = "synthetic-google-test-value";
        check(Engine.validGoogleKeyFormat(example), "valid printable input");
        check(!Engine.validGoogleKeyFormat("short") && !Engine.validGoogleKeyFormat(null), "incomplete input");
        check(!Engine.validGoogleKeyFormat(example + "\nmore") && !Engine.validGoogleKeyFormat(example + "한"), "no header controls or Unicode substitution");
        check(!Engine.validGoogleKeyFormat(example + " ") && !Engine.validGoogleKeyFormat(new String(new char[501]).replace('\0', 'a')), "reject spaces and oversized key");
        check(PolishPrompt.forMode("original").contains("Do not rephrase")
                && PolishPrompt.forMode("minimal").contains("Do not rewrite")
                && PolishPrompt.forMode("clean").contains("word-order")
                && PolishPrompt.forMode("structured").contains("numbered outline")
                && PolishPrompt.forMode("professional").contains("work communication"),
                "five direct polish prompts retain their separate semantics");

        EditorGuard guard = new EditorGuard();
        check(!guard.isActive(), "initially idle");
        long first = guard.begin();
        check(guard.accepts(first), "current recording accepted");
        guard.invalidate();
        check(!guard.accepts(first) && !guard.isActive(), "cancel drops pending result");
        long second = guard.begin();
        check(!guard.accepts(first) && guard.accepts(second), "new editor rejects old result");
        long third = guard.begin();
        check(!guard.accepts(second) && guard.accepts(third), "new capture rejects old result");
        guard.invalidate();
        check(!guard.accepts(third), "hidden keyboard rejects result");
        RecoveryResult recovery = RecoveryResult.ACTIVE;
        long current = guard.begin();
        RecoveryResult.Snapshot saved = recovery.saveIfCurrent(guard, current, "완성된 문장");
        check(saved != null && recovery.latest() == saved, "current failed insertion can be recovered");
        check(recovery.saveIfCurrent(guard, current, "") == null && recovery.latest() == saved,
                "empty response cannot overwrite recovered text");
        guard.invalidate();
        check(recovery.saveIfCurrent(guard, current, "늦은 응답") == null
                && recovery.latest() == saved, "cancelled response cannot replace recovery");
        long next = guard.begin();
        RecoveryResult.Snapshot newer = recovery.saveIfCurrent(guard, next, "새 문장");
        recovery.clear(saved.id);
        check(recovery.latest() == newer, "old card cannot discard newer result");
        recovery.clear(newer.id);
        check(recovery.latest() == null, "user can discard recovered text");
        guard.invalidate();
        check(TextInsertion.replaceSelection("앞 뒤", 2, 2, "음성 ").equals("앞 음성 뒤"), "cursor insertion preserves text");
        check(TextInsertion.replaceSelection("앞 선택 뒤", 2, 4, "음성").equals("앞 음성 뒤"), "selected text replaced");
        check(TextInsertion.replaceSelection("앞 선택 뒤", 4, 2, "음성").equals("앞 음성 뒤"), "reversed selection replaced");
        check(TextInsertion.replaceSelection("", 0, 0, "한국어\n음성").equals("한국어\n음성"), "empty editor and multiline Korean");
        check(TextInsertion.replaceSelection("🙂뒤", 2, 2, "음성").equals("🙂음성뒤"), "emoji preserved");
        reject(() -> TextInsertion.replaceSelection("🙂뒤", 1, 1, "음성"), "split emoji rejected");
        reject(() -> TextInsertion.replaceSelection("입력", -1, 0, "음성"), "unknown selection rejected");
        reject(() -> TextInsertion.replaceSelection("입력", 0, 9, "음성"), "out of range selection rejected");
        String emptyEditor = TextInsertion.editorText("여기에 입력하세요", true);
        check(emptyEditor.isEmpty(), "placeholder is not editor content");
        check(TextInsertion.replaceSelection(emptyEditor,
                TextInsertion.editorSelection(emptyEditor, -1), TextInsertion.editorSelection(emptyEditor, -1),
                "음성").equals("음성"), "empty placeholder editor accepts safe cursor insertion");
        check(TextInsertion.editorText(null, false).isEmpty(), "null editor content is empty");
        check(TextInsertion.editorText("실제 입력", false).equals("실제 입력"), "actual input preserved");
        check(TextInsertion.editorSelection("실제 입력", 3) == 3, "known cursor preserved");
        reject(() -> TextInsertion.replaceSelection("실제 입력",
                TextInsertion.editorSelection("실제 입력", -1), 0, "음성"), "unknown nonempty cursor still rejected");
        for (int index = 0; index < 5; index++) {
            check(RadialGeometry.pick(RadialGeometry.x(index, true), RadialGeometry.y(index), true) == index,
                    "left-edge inward menu selects " + Modes.IDS[index]);
            check(RadialGeometry.pick(RadialGeometry.x(index), RadialGeometry.y(index)) == index,
                    "radial drag selects " + Modes.IDS[index]);
            check(RadialGeometry.pick(RadialGeometry.x(index) * 1.2, RadialGeometry.y(index) * 1.2) == index,
                    "radial sector tolerant of distance " + index);
        }
        check(RadialGeometry.pick(0, 0) == -1, "hold and release at origin does not change mode");
        check(RadialGeometry.pick(-20, 0) == -1, "radial dead zone");
        check(RadialGeometry.pick(108, 0) == -1, "outside semicircle rejected");
        check(RadialGeometry.pick(-200, 0) == -1, "drag beyond menu cancels selection");
        check(RadialGeometry.pick(Double.NaN, 0) == -1, "invalid gesture rejected");
        System.out.println("PASS: " + checks + " Android floating voice checks");
    }

    /** 100 ms frames: 2.5 s of tone, then half a second of silence. */
    private static byte[] speech(int frames, int loudness) {
        byte[] pcm = new byte[frames * LiveSpeech.FRAME];
        for (int i = 0; i < pcm.length; i += 2) {
            if (i / LiveSpeech.FRAME % 30 < 25) {
                pcm[i] = (byte) loudness;
                pcm[i + 1] = (byte) (loudness >> 8);
            }
        }
        return pcm;
    }

    private static void check(boolean condition, String label) {
        checks++;
        if (!condition) {
            throw new AssertionError(label);
        }
    }

    private static void reject(Runnable operation, String label) {
        boolean rejected = false;
        try {
            operation.run();
        } catch (IllegalArgumentException expected) {
            rejected = true;
        }
        check(rejected, label);
    }
}
