package com.ultrastt.androidvoice;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.provider.Settings;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.ScrollView;
import android.widget.Spinner;
import android.widget.Switch;
import android.widget.TextView;

public final class SettingsActivity extends Activity implements android.content.SharedPreferences.OnSharedPreferenceChangeListener {
    private Preferences preferences;
    private EditText server;
    private EditText token;
    private TextView status;
    private TextView connection;
    private ApiKeyPanel apiKeyPanel;
    private ApiKeyPanel googleKeyPanel;
    private Button googleTest;
    private TextView googleStatus;
    private int googleRevision;
    private ApiUsageStore apiUsageStore;
    private TextView apiUsageSummary;
    private TextView transcriptionUsage;
    private TextView polishUsage;
    private TextView apiConnectionStatus;
    private Button apiConnectionTest;
    private int apiConnectionRevision;
    private LinearLayout legacySection;
    private LinearLayout directSection;
    private RadioGroup engineSelector;
    private RadioButton legacyChoice;
    private RadioButton directChoice;
    private TextView engineStatus;
    private Spinner modeSelector;
    private Switch quickSwitch;
    private Switch polishSwitch;
    private TextView modeHeading;
    private TextView googleSummary;
    private RecoveryView recovery;
    private boolean probing;

    @Override
    public void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        preferences = new Preferences(this);
        apiUsageStore = new ApiUsageStore(this);
        ScrollView scroll = new ScrollView(this);
        LinearLayout content = Ui.column(this, 22);
        content.setOnApplyWindowInsetsListener((view, insets) -> {
            int padding = Ui.dp(this, 22);
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets bars = insets.getInsets(android.view.WindowInsets.Type.systemBars());
                view.setPadding(padding + bars.left, padding + bars.top, padding + bars.right, padding + bars.bottom);
            } else {
                view.setPadding(padding + insets.getSystemWindowInsetLeft(), padding + insets.getSystemWindowInsetTop(),
                        padding + insets.getSystemWindowInsetRight(), padding + insets.getSystemWindowInsetBottom());
            }
            return insets;
        });
        scroll.addView(content);
        ImageView icon = new ImageView(this);
        icon.setImageResource(R.drawable.app_icon);
        icon.setContentDescription("Ultra STT 녹색 마이크");
        content.addView(icon, new LinearLayout.LayoutParams(Ui.dp(this, 64), Ui.dp(this, 64)));
        content.addView(Ui.text(this, "Ultra STT", 30, true));
        content.addView(Ui.text(this, "키보드는 그대로. 말하기만 더 가볍게.", 17, false));
        recovery = new RecoveryView(this, null);
        content.addView(recovery, Ui.block(this));
        content.addView(Ui.text(this,
                "입력창 위에 반투명 마이크가 나타납니다. 짧게 누르면 녹음, 누른 뒤 바로 움직이면 위치 이동입니다. 가만히 길게 누르면 진동 후 반원 모드 메뉴가 열립니다. 원하는 아이콘으로 밀고 손을 떼세요. 이동한 위치는 기억합니다.", 14, false));
        addButton(content, "마이크 위치 초기화", () -> {
            preferences.resetBubblePosition();
            refreshService();
            android.widget.Toast.makeText(this, "마이크를 입력창 위 기본 위치로 되돌렸습니다.", android.widget.Toast.LENGTH_SHORT).show();
        });
        content.addView(Ui.text(this, "엔진 선택", 19, true));
        engineStatus = Ui.text(this, "", 15, true);
        engineStatus.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        content.addView(engineStatus);
        engineSelector = new RadioGroup(this);
        legacyChoice = engineChoice("개인 PC 연결\n연결해 둔 PC에서 음성 인식 및 다듬기", Ui.GREEN);
        directChoice = engineChoice("온라인 직접 연결\nGoogle Gemini · OpenAI", android.graphics.Color.rgb(56, 189, 248));
        engineSelector.addView(directChoice, Ui.block(this));
        engineSelector.addView(legacyChoice, Ui.block(this));
        engineSelector.check(Engine.OPENAI.equals(preferences.engine()) ? directChoice.getId() : legacyChoice.getId());
        engineSelector.setOnCheckedChangeListener((group, checked) -> {
            preferences.engine(checked == directChoice.getId() ? Engine.OPENAI : Engine.LEGACY);
            updateEngineSections();
            refreshService();
        });
        content.addView(engineSelector, Ui.block(this));
        content.addView(Ui.text(this,
                "카드를 누르면 저장됩니다. 다음 녹음부터 적용되며, 기존 서버 연결과 API 키는 서로 덮어쓰지 않습니다.", 13, false));

        legacySection = Ui.column(this, 0);
        connection = Ui.text(this, "", 15, true);
        legacySection.addView(connection);
        addButton(legacySection, "PC 서버 연결 확인", this::probeConnection);
        content.addView(legacySection);

        directSection = Ui.column(this, 0);
        quickSwitch = new Switch(this);
        quickSwitch.setText("초고속 기본 · Gemini Live");
        quickSwitch.setTextColor(Ui.GREEN);
        quickSwitch.setOnCheckedChangeListener((button, enabled) -> {
            if (Engine.OPENAI.equals(preferences.engine()) && enabled != preferences.quickEnabled() && preferences.hasGoogleKey()) {
                preferences.quickEnabled(enabled);
                updateEngineSections();
                refreshService();
            }
        });
        directSection.addView(quickSwitch, Ui.block(this));
        googleSummary = Ui.text(this, "", 13, false);
        directSection.addView(googleSummary, Ui.block(this));
        googleKeyPanel = new ApiKeyPanel(this, new ApiKeyPanel.Store() {
            public boolean hasKey() { return preferences.hasGoogleKey(); }
            public void save(String key) throws java.security.GeneralSecurityException {
                preferences.saveGoogleKey(key);
                resetGoogleTest();
                updateEngineSections();
                refreshService();
            }
            public void clear() throws java.security.GeneralSecurityException {
                preferences.clearGoogleKey();
                resetGoogleTest();
                updateEngineSections();
                refreshService();
            }
        }, "Google Gemini");
        directSection.addView(googleKeyPanel, Ui.block(this));
        googleTest = Ui.button(this, "Google 연결 테스트");
        googleTest.setOnClickListener(view -> probeGoogle());
        directSection.addView(googleTest, Ui.block(this));
        googleStatus = Ui.text(this, "", 14, true);
        googleStatus.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        directSection.addView(googleStatus);
        resetGoogleTest();
        directSection.addView(Ui.text(this, "OpenAI는 선택 사항입니다. 네 가지 스타일로 다듬을 때 전사문을 보내며, 초고속을 끄면 녹음한 음성도 OpenAI로 보냅니다.", 13, false), Ui.block(this));
        apiConnectionStatus = Ui.text(this, "", 14, true);
        apiConnectionStatus.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        apiKeyPanel = new ApiKeyPanel(this, new ApiKeyPanel.Store() {
            public boolean hasKey() { return preferences.hasOpenAiKey(); }
            public void save(String key) throws java.security.GeneralSecurityException {
                preferences.saveOpenAiKey(key);
                resetApiConnectionTest();
            }
            public void clear() throws java.security.GeneralSecurityException {
                preferences.clearOpenAiKey();
                resetApiConnectionTest();
            }
        });
        directSection.addView(apiKeyPanel, Ui.block(this));
        apiConnectionTest = Ui.button(this, "OpenAI 연결 테스트");
        apiConnectionTest.setOnClickListener(view -> probeOpenAi());
        directSection.addView(apiConnectionTest, Ui.block(this));
        directSection.addView(apiConnectionStatus);
        resetApiConnectionTest();
        directSection.addView(Ui.text(this,
                "아래 집계는 OpenAI 호출만 포함합니다. Google과 OpenAI의 API 비용은 각각 발생할 수 있습니다.", 12, false));
        directSection.addView(Ui.text(this, "이 기기의 OpenAI API 사용량", 19, true));
        directSection.addView(Ui.text(this,
                "이 앱에서 관측한 직접 연결 POST만 집계합니다. 연결 확인 GET·기존 엔진·PC/CLI 사용량은 포함하지 않습니다. 계정 전체 사용량이나 청구서가 아니며, 실제 적용 tier와 응답 사용량이 없는 요청은 금액을 추정하지 않습니다. 음성·전사문은 저장하지 않습니다.", 12, false));
        apiUsageSummary = Ui.text(this, "", 15, true);
        transcriptionUsage = Ui.text(this, "", 13, false);
        polishUsage = Ui.text(this, "", 13, false);
        directSection.addView(apiUsageSummary, Ui.block(this));
        directSection.addView(transcriptionUsage, Ui.block(this));
        directSection.addView(polishUsage, Ui.block(this));
        addButton(directSection, "이 기기의 API 사용량 초기화", () -> new AlertDialog.Builder(this)
                .setTitle("API 사용량을 초기화할까요?")
                .setMessage("이 기기에 저장된 직접 연결 집계만 지웁니다. API 키와 서버 설정은 유지됩니다. 진행 중인 요청이 끝나면 새 집계가 다시 나타날 수 있습니다.")
                .setNegativeButton("취소", null)
                .setPositiveButton("초기화", (dialog, which) -> {
                    try { apiUsageStore.reset(); refreshApiUsage(); }
                    catch (RuntimeException error) {
                        android.widget.Toast.makeText(this, "사용량을 초기화하지 못했습니다.", android.widget.Toast.LENGTH_SHORT).show();
                    }
                }).show());
        content.addView(directSection);
        status = Ui.text(this, "", 13, false);
        content.addView(status);
        updateEngineSections();

        content.addView(Ui.text(this, "처음 한 번만 준비해 주세요", 19, true));
        addButton(content, "1  마이크 권한 허용", () -> requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, 1));
        addButton(content, "2  작은 음성 버튼 켜기 (접근성)", this::openAccessibility);
        content.addView(Ui.text(this,
                "접근성에서 ‘Ultra STT 작은 음성 버튼’을 켜 주세요. 입력창을 감지하고 전사문을 커서에 넣는 데만 사용합니다. 화면 이력·비밀번호는 수집하지 않습니다. 기본 키보드는 바꾸지 않습니다.", 13, false));
        content.addView(Ui.text(this,
                "‘제한된 설정’이 표시되면: 휴대폰 설정 → 애플리케이션 → Ultra STT → 우측 상단 메뉴 → 제한된 설정 허용 후 접근성을 켜 주세요.", 12, false));
        Switch floating = new Switch(this);
        floating.setText(R.string.show_floating_button);
        floating.setTextColor(Ui.TEXT);
        floating.setChecked(preferences.floatingEnabled());
        floating.setOnCheckedChangeListener((button, checked) -> {
            preferences.floatingEnabled(checked);
            refreshService();
        });
        content.addView(floating, Ui.block(this));

        modeHeading = Ui.text(this, "다듬기 모드", 19, true);
        content.addView(modeHeading);
        Spinner modes = new Spinner(this);
        modeSelector = modes;
        ArrayAdapter<String> adapter = new ArrayAdapter<>(this, android.R.layout.simple_spinner_item, Modes.LABELS);
        adapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        modes.setAdapter(adapter);
        modes.setSelection(Modes.index(preferences.mode()));
        modes.setOnItemSelectedListener(new android.widget.AdapterView.OnItemSelectedListener() {
            @Override
            public void onItemSelected(android.widget.AdapterView<?> parent, View view, int position, long id) {
                preferences.mode(Modes.IDS[position]);
                refreshService();
            }

            @Override
            public void onNothingSelected(android.widget.AdapterView<?> parent) {}
        });
        content.addView(modes, Ui.block(this));
        Switch polish = new Switch(this);
        polishSwitch = polish;
        polish.setText(R.string.polish_enabled);
        polish.setTextColor(Ui.TEXT);
        polish.setChecked(preferences.polishEnabled());
        polish.setOnCheckedChangeListener((button, checked) -> preferences.polishEnabled(checked));
        content.addView(polish, Ui.block(this));
        updateEngineSections();

        content.addView(Ui.text(this, "바로 테스트", 19, true));
        EditText test = field("이 입력창을 눌러 작은 마이크를 확인해 보세요", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        test.setId(R.id.voice_test_editor);
        test.setMinLines(2);
        test.setSaveEnabled(false);
        content.addView(test, Ui.block(this));

        LinearLayout advanced = Ui.column(this, 0);
        advanced.setVisibility(View.GONE);
        addButton(content, "고급 연결 설정 (일반적으로 불필요)", () -> advanced.setVisibility(
                advanced.getVisibility() == View.VISIBLE ? View.GONE : View.VISIBLE));
        advanced.addView(Ui.text(this, "개인 PC 서버 주소", 15, true));
        server = field("HTTPS 서버 주소", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        server.setText(preferences.endpoint());
        advanced.addView(server, Ui.block(this));
        token = field("인증 토큰 변경할 때만 입력", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        token.setSaveEnabled(false);
        token.setImportantForAutofill(EditText.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        advanced.addView(token, Ui.block(this));
        addButton(advanced, "연결 설정 저장", () -> {
            try {
                preferences.save(server.getText().toString(), token.getText().toString().trim());
                token.setText("");
                updateStatus();
                status.setText(R.string.setup_saved);
            } catch (IllegalArgumentException error) {
                status.setText(error.getMessage());
            } catch (java.security.GeneralSecurityException error) {
                status.setText("인증 정보를 저장하지 못했습니다. PC 연결 설정을 다시 받아 주세요.");
            }
        });
        legacySection.addView(advanced);
        legacySection.addView(Ui.text(this,
                "개인 PC 연결을 선택하면 Tailscale을 통해 켜져 있는 PC에서 음성을 인식합니다. AI 다듬기 시 PC에서 OpenAI로 전사문을 전송합니다. 녹음·전사 이력은 저장하지 않습니다. 입력하지 못한 마지막 문장만 앱이 실행되는 동안 임시 보관하며, 닫기 또는 앱 종료 시 사라집니다.", 12, false));
        setContentView(scroll);
        scroll.requestApplyInsets();
    }

    private void openAccessibility() {
        startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS));
    }

    private void refreshService() {
        VoiceAccessibilityService service = VoiceAccessibilityService.active();
        if (service != null) {
            service.settingsChanged();
        }
    }

    private EditText field(String hint, int inputType) {
        EditText field = new EditText(this);
        field.setHint(hint);
        field.setTextColor(Ui.TEXT);
        field.setHintTextColor(Ui.MUTED);
        field.setTextSize(14);
        field.setInputType(inputType);
        return field;
    }

    private void addButton(LinearLayout content, String label, Runnable action) {
        Button button = Ui.button(this, label);
        button.setOnClickListener(view -> action.run());
        content.addView(button, Ui.block(this));
    }

    private void updateStatus() {
        if (connection == null) {
            return;
        }
        modeSelector.setSelection(Modes.index(preferences.mode()));
        updateEngineSections();
        apiKeyPanel.refresh();
        googleKeyPanel.refresh();
        boolean configured = false;
        if (Engine.LEGACY.equals(preferences.engine())) {
            try {
                configured = Endpoint.validToken(preferences.token());
            } catch (java.security.GeneralSecurityException ignored) {}
        }
        connection.setText(probing ? "PC 서버 연결을 확인하는 중입니다…"
                : getString(configured ? R.string.connection_ready : R.string.connection_missing));
        connection.setTextColor(configured && !probing ? Ui.GREEN : Ui.MUTED);
        boolean microphone = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
        boolean accessibility = VoiceAccessibilityService.active() != null;
        status.setText(getString(R.string.permission_summary,
                microphone ? "✓" : "미허용", accessibility ? "✓" : "접근성 설정 필요"));
    }

    private void refreshApiUsage() {
        if (apiUsageSummary == null) return;
        try {
            ApiUsageStore.Row transcription = apiUsageStore.row(ApiUsageEvent.TRANSCRIBE);
            ApiUsageStore.Row polish = apiUsageStore.row(ApiUsageEvent.POLISH);
            long known = transcription.costKnown + polish.costKnown;
            long unknown = Math.max(0, transcription.calls - transcription.costKnown)
                    + Math.max(0, polish.calls - polish.costKnown);
            java.math.BigDecimal usd = java.math.BigDecimal.valueOf(transcription.costNanoUsd, 9)
                    .add(java.math.BigDecimal.valueOf(polish.costNanoUsd, 9)).stripTrailingZeros();
            long catalogDate = apiUsageStore.priceCatalogDate();
            String digits = Long.toString(catalogDate);
            String dateLabel = digits.length() == 8 ? digits.substring(0, 4) + "-"
                    + digits.substring(4, 6) + "-" + digits.substring(6) : "미확인";
            String estimate = known == 0 ? "예상액 계산 불가 (확인된 요청 0건)"
                    : "확인된 일부 예상액 USD $" + usd.toPlainString() + " (" + known + "건)";
            apiUsageSummary.setText("관측 API 호출 " + (transcription.calls + polish.calls) + "건 · 성공 "
                    + (transcription.success + polish.success) + " · 오류 "
                    + (transcription.error + polish.error) + " · 전송 결과 미확인 "
                    + (transcription.transportUnknown + polish.transportUnknown) + "\n"
                    + estimate + " · 금액 미확인 " + unknown + "건"
                    + "\n저장된 예상액의 요율 기준일: " + dateLabel
                    + (catalogDate != ApiUsageStore.PRICE_CATALOG_DATE
                    ? "\n요율 기준이 현재 버전과 다릅니다. 기존 합계는 보존되지만 새 요청은 집계하지 않습니다. 계속 집계하려면 초기화해 주세요." : "")
                    + (ApiUsageStore.persistenceUnavailable()
                    ? "\n일부 사용량을 저장하지 못했습니다. 표시된 건수와 예상액이 누락될 수 있습니다." : ""));
            transcriptionUsage.setText(usageRow(transcription, "전사 · gpt-transcribe", false));
            polishUsage.setText(usageRow(polish, "다듬기 · gpt-6-luna", true));
        } catch (ApiUsageStore.CatalogCorrupt error) {
            apiUsageSummary.setText("저장된 API 사용량이 손상되었습니다. 원본 집계는 보존하고 새 요청의 집계를 중단했습니다. 다시 집계하려면 아래에서 명시적으로 초기화해 주세요.");
            transcriptionUsage.setText("");
            polishUsage.setText("");
        } catch (RuntimeException error) {
            apiUsageSummary.setText("이 기기의 API 사용량을 읽지 못했습니다.");
            transcriptionUsage.setText("");
            polishUsage.setText("");
        }
    }

    private String usageRow(ApiUsageStore.Row row, String title, boolean tiered) {
        if (row.calls == 0) return title + " · 기록 없음";
        StringBuilder text = new StringBuilder(title).append(" · ").append(row.calls).append("건")
                .append(" (성공 ").append(row.success).append(" / 오류 ").append(row.error)
                .append(" / 전송 결과 미확인 ").append(row.transportUnknown).append(")\n");
        if (tiered) {
            text.append("tier 요청 priority · 실제 priority ").append(row.tierPriority)
                    .append(" / default ").append(row.tierDefault).append(" / flex ").append(row.tierFlex)
                    .append(" / 기타 ").append(row.tierOther).append(" / 미확인 ").append(row.tierUnknown)
                    .append("\n응답 모델 일치 ").append(row.modelRequested).append(" / 기타 ")
                    .append(row.modelOther).append(" / 미확인 ").append(row.modelUnknown).append("\n");
        }
        text.append("입력 토큰 ").append(metric(row.inputSum, row.inputKnown, row.calls))
                .append(" · 출력 ").append(metric(row.outputSum, row.outputKnown, row.calls))
                .append(" · 합계 ").append(metric(row.totalSum, row.totalKnown, row.calls));
        if (tiered) {
            text.append("\n캐시 읽기 ").append(metric(row.cachedSum, row.cachedKnown, row.calls))
                    .append(" · 캐시 쓰기 ").append(metric(row.cacheWriteSum, row.cacheWriteKnown, row.calls));
        }
        text.append("\n응답 음성 길이 ");
        if (row.durationKnown == 0) text.append("미확인 ").append(row.calls).append("건");
        else text.append(row.durationMillis).append(" ms (확인 ").append(row.durationKnown)
                .append("건, 미확인 ").append(Math.max(0, row.calls - row.durationKnown)).append("건)");
        return text.toString();
    }

    private String metric(long sum, long known, long calls) {
        return known == 0 ? "미확인 " + calls + "건" : sum + " (확인 " + known + "건, 미확인 "
                + Math.max(0, calls - known) + "건)";
    }

    private void updateEngineSections() {
        boolean direct = Engine.OPENAI.equals(preferences.engine());
        int selectedId = direct ? directChoice.getId() : legacyChoice.getId();
        if (engineSelector.getCheckedRadioButtonId() != selectedId) {
            engineSelector.check(selectedId);
        }
        legacyChoice.setBackground(Ui.background(this, Ui.PANEL, !direct));
        android.graphics.drawable.GradientDrawable directBackground = Ui.background(this,
                android.graphics.Color.rgb(12, 34, 66), false);
        directBackground.setStroke(Ui.dp(this, direct ? 2 : 1), direct
                ? android.graphics.Color.rgb(56, 189, 248) : android.graphics.Color.rgb(35, 67, 80));
        directChoice.setBackground(directBackground);
        boolean quick = preferences.quickEnabled();
        quickSwitch.setEnabled(preferences.hasGoogleKey() && (!quick || preferences.hasOpenAiKey()));
        quickSwitch.setChecked(quick);
        googleSummary.setText(quick
                ? "녹음 중 음성을 Google로 보냅니다. " + (preferences.hasOpenAiKey()
                    ? "스타일을 고르면 이번 한 번만 OpenAI로 다듬습니다."
                    : "초고속은 Google 키만으로 사용할 수 있습니다. 스타일 다듬기에는 OpenAI 키가 필요합니다.")
                : preferences.hasGoogleKey()
                    ? "초고속을 켜면 녹음 중 음성을 Google로 보냅니다."
                    : "Google AI Studio에서 발급받은 본인 키를 저장하면 초고속이 켜집니다. 녹음 중 음성을 Google로 전송하며 API 요금이 발생할 수 있습니다.");
        if (modeHeading != null && polishSwitch != null) {
            modeHeading.setVisibility(quick ? View.GONE : View.VISIBLE);
            modeSelector.setVisibility(quick ? View.GONE : View.VISIBLE);
            polishSwitch.setVisibility(quick ? View.GONE : View.VISIBLE);
        }
        engineStatus.setText(!direct ? "개인 PC 연결" : quick ? "초고속 · Google Gemini Live"
                : preferences.hasOpenAiKey() ? "OpenAI · GPT Transcribe"
                : "아래에서 Google 또는 OpenAI 키를 저장해 주세요.");
        legacySection.setVisibility(direct ? View.GONE : View.VISIBLE);
        directSection.setVisibility(direct ? View.VISIBLE : View.GONE);
    }

    private RadioButton engineChoice(String label, int color) {
        RadioButton choice = new RadioButton(this);
        choice.setId(View.generateViewId());
        choice.setText(label);
        choice.setTextColor(Ui.TEXT);
        choice.setTextSize(16);
        choice.setMinHeight(Ui.dp(this, 104));
        choice.setPadding(Ui.dp(this, 12), Ui.dp(this, 14), Ui.dp(this, 12), Ui.dp(this, 14));
        choice.setButtonTintList(android.content.res.ColorStateList.valueOf(color));
        return choice;
    }

    private void importPairing() {
        try {
            if (preferences.importPairing()) {
                server.setText(preferences.endpoint());
                updateStatus();
            }
        } catch (java.security.GeneralSecurityException error) {
            status.setText(error.getMessage());
        }
    }

    @Override
    protected void onStart() {
        super.onStart();
        preferences.observe(this);
    }

    @Override
    protected void onStop() {
        preferences.unobserve(this);
        super.onStop();
    }

    @Override
    public void onSharedPreferenceChanged(android.content.SharedPreferences store, String key) {
        if ("mode".equals(key)) {
            modeSelector.setSelection(Modes.index(preferences.mode()));
        } else if ("google-live-iv".equals(key) || "quick-enabled".equals(key)
                || "openai-key-nonce".equals(key)) {
            updateEngineSections();
            refreshService();
        } else if ("engine".equals(key)) {
            resetApiConnectionTest();
            resetGoogleTest();
            updateEngineSections();
            updateStatus();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        refreshApiUsage();
        recovery.show(RecoveryResult.ACTIVE.latest());
        updateStatus();
        importPairing();
        probeConnection();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        refreshApiUsage();
        recovery.show(RecoveryResult.ACTIVE.latest());
        updateStatus();
        importPairing();
        probeConnection();
    }

    private void resetGoogleTest() {
        googleRevision++;
        googleTest.setEnabled(preferences.hasGoogleKey());
        googleStatus.setText(preferences.hasGoogleKey()
                ? "연결 미확인 · 음성 없이 Gemini Live 연결만 확인합니다."
                : "키를 저장한 뒤 연결을 확인할 수 있습니다.");
        googleStatus.setTextColor(Ui.MUTED);
    }

    private void probeGoogle() {
        if (!googleTest.isEnabled()) return;
        final int revision = ++googleRevision;
        googleTest.setEnabled(false);
        googleStatus.setText("Google 연결 확인 중…");
        googleStatus.setTextColor(Ui.MUTED);
        new Thread(() -> {
            boolean connected;
            try {
                connected = GeminiLive.checkConnection(preferences.googleKey());
            } catch (java.security.GeneralSecurityException failure) {
                connected = false;
            }
            final boolean ok = connected;
            runOnUiThread(() -> {
                if (isFinishing() || isDestroyed() || revision != googleRevision) return;
                googleTest.setEnabled(preferences.hasGoogleKey());
                googleStatus.setText(ok ? "✓ 연결 성공 · Gemini Live"
                        : "연결 실패 · 네트워크, Google 키 및 모델 사용 권한을 확인해 주세요.");
                googleStatus.setTextColor(ok ? Ui.GREEN : android.graphics.Color.rgb(255, 139, 139));
            });
        }, "UltraSTTGoogleConnectionCheck").start();
    }

    private void resetApiConnectionTest() {
        apiConnectionRevision++;
        if (apiConnectionTest != null) apiConnectionTest.setEnabled(preferences.hasOpenAiKey());
        if (apiConnectionStatus != null) {
            apiConnectionStatus.setText("연결 미확인 · 저장한 키로 모델 조회만 확인합니다. 음성을 보내지 않습니다.");
            apiConnectionStatus.setTextColor(Ui.MUTED);
        }
    }

    private void probeOpenAi() {
        if (!apiConnectionTest.isEnabled()) return;
        final int expected = ++apiConnectionRevision;
        apiConnectionTest.setEnabled(false);
        apiConnectionStatus.setText("OpenAI 연결 확인 중…");
        apiConnectionStatus.setTextColor(Ui.MUTED);
        new Thread(() -> {
            ConnectionProbe.Result checked;
            try {
                checked = DirectOpenAi.checkConnection(HttpTransport.openAiClient(), preferences.openAiKey());
            } catch (java.security.GeneralSecurityException failure) {
                checked = new ConnectionProbe.Result(false, "저장된 API 키를 읽지 못했습니다. 키 수정에서 다시 저장해 주세요.");
            }
            final ConnectionProbe.Result result = checked;
            runOnUiThread(() -> {
                if (isFinishing() || isDestroyed() || expected != apiConnectionRevision) return;
                apiConnectionTest.setEnabled(preferences.hasOpenAiKey());
                apiConnectionStatus.setText(result.message);
                apiConnectionStatus.setTextColor(result.verified ? Ui.GREEN : android.graphics.Color.rgb(255, 139, 139));
            });
        }, "UltraSTTOpenAiConnectionCheck").start();
    }

    private void probeConnection() {
        if (!Engine.LEGACY.equals(preferences.engine()) || probing || !preferences.hasToken()) {
            return;
        }
        final String endpoint;
        final String credential;
        final String address;
        try {
            endpoint = preferences.endpoint();
            credential = preferences.token();
            address = preferences.serverAddress();
        } catch (java.security.GeneralSecurityException error) {
            connection.setText(R.string.connection_missing);
            return;
        }
        probing = true;
        connection.setText("PC 서버 연결을 확인하는 중입니다…");
        connection.setTextColor(Ui.MUTED);
        new Thread(() -> {
            ConnectionProbe.Result result = ConnectionProbe.check(endpoint, credential, address);
            runOnUiThread(() -> {
                probing = false;
                if (!isFinishing() && !isDestroyed()) {
                    connection.setText(result.verified ? getString(R.string.connection_verified) : result.message);
                    connection.setTextColor(result.verified ? Ui.GREEN : Ui.MUTED);
                }
            });
        }, "UltraSTTConnectionCheck").start();
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        updateStatus();
    }
}
