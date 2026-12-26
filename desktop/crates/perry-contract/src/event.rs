//! `ShellEvent`: every user action the shell and the input hooks deliver to the engine.

use perry_platform::geometry::Point;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::card::NotchAnswer;
use crate::state::brain::{AcpAgentRow, ModelChoice, ModelProfileRow};
use crate::state::connectors::{ConnectorSecret, Endpoint};
use crate::state::home::{ComposerMode, ScrollPosition, Selection};
use crate::state::onboarding::MemoryService;
use crate::state::settings::{PreferenceKey, VoiceService};
use crate::ui::WindowKind;
use crate::wire::TargetHint;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShellEvent {
    TalkKeyDown,
    TalkHoldCommitted,
    TalkKeyUp,
    TalkHoldCancelled,
    BargeIn,
    TypeGesture,
    DictateBegin {
        steering: bool,
    },
    DictateFinish,
    DictateCancel,
    OpenHotkey,
    ToggleNotch,
    Escape,
    CircleBegin {
        point: Point,
    },
    CircleMove {
        point: Point,
    },
    CircleEnd {
        point: Point,
    },

    PointerMoved {
        screen: Option<String>,
        point: Point,
    },
    GlobalClick {
        point: Point,
    },

    /// The id of a row in `notch.peek_rows`.
    PeekOpen {
        row: String,
    },
    PeekExpand,
    PeekSettings,
    PeekApps,
    PeekBack,
    ShowInteraction,
    CollapseNotch,
    ShowWorkspace,
    /// `NotchStatusController.openConversation`: a click on the status pill shows the panel.
    OpenConversation,
    OpenStatusLine {
        id: Uuid,
    },
    MeasureEntry {
        id: Uuid,
        height: f64,
    },
    /// The peek view's measured height (`NotchExpansion.peekHeight`).
    MeasurePeek {
        height: f64,
    },
    MeasureWorkspace {
        height: Option<f64>,
    },
    /// The onboarding notch view's measured height, or `None` once it disappears.
    MeasureOnboarding {
        height: Option<f64>,
    },
    DismissCurrent,
    NotchAnswer {
        entry_id: Uuid,
        answer: NotchAnswer,
    },

    TaskPause,
    TaskResume,
    TaskStop,
    TaskRetry,
    TaskSteer {
        text: String,
    },
    TaskTakeOver,
    ToggleStripExpanded,

    GuideDone,
    GuideBack,
    GuideSkip,
    GuideRepoint,
    GuideSelectMarker {
        index: u32,
    },
    GuideChooseInput {
        index: u32,
    },
    GuideTakeOver,
    GuideStop,

    RoutineStopRecording,
    RoutineDiscard,
    RoutineSave,
    RoutineSaveAndTry,
    RoutineRun,
    RoutineEdit {
        name: String,
        parameterized: Vec<u32>,
        values: Vec<(String, String)>,
    },
    RoutineToggleRecording,
    RoutineRunLibrary {
        id: Uuid,
    },
    RoutineRemove {
        id: Uuid,
    },

    ClickStart {
        for_reply: bool,
    },
    ClickSendNow,
    ClickFinishListening,
    ClickReset,
    ClickCancel,

    NewDraftChanged {
        text: String,
    },
    SubmitComposer {
        text: String,
        background: bool,
    },
    StartConversation {
        text: String,
    },
    Send {
        thread: Uuid,
        text: String,
    },
    DraftChanged {
        thread: Uuid,
        text: String,
    },
    Stop {
        thread: Uuid,
    },
    /// `HomeModel.sendQueuedNow(threadID:id:)`: the queued row's "Send now".
    SendQueuedNow {
        thread: Uuid,
        id: Uuid,
    },
    RemoveQueued {
        thread: Uuid,
        id: Uuid,
    },
    ResolveInterrupted {
        thread: Uuid,
    },
    RestoreWaitingInput {
        thread: Uuid,
        input: Uuid,
    },
    RemoveWaitingInput {
        thread: Uuid,
        input: Uuid,
    },
    RetryInputSave {
        input: Uuid,
    },
    DiscardUnsavedInput {
        input: Uuid,
    },
    ForgetMemory {
        id: Uuid,
    },
    /// `YouSettingsPage`: "Remember between conversations".
    SetMemoryEnabled {
        enabled: bool,
    },
    /// `YouSettingsPage`: one category switch, by `MemoryRecord.Category` raw value.
    SetMemoryCategory {
        category: String,
        enabled: bool,
    },
    /// `YouSettingsPage.saveProfile`: on submit or when the field loses focus.
    SetProfileField {
        field: String,
        value: String,
    },
    /// `YouSettingsPage.importNotes`: the pasted answer from ChatGPT or Claude.
    ImportMemoryNotes {
        text: String,
    },
    /// `YouSettingsPage` "Erase memory", after the UI's confirmation: notes and profile only.
    EraseMemory,
    /// Closes the memory page's error dialog.
    DismissMemoryError,
    /// `FilesPage.task`: lists every pile again. Also sent by the engine itself when Files is selected.
    ListFiles,
    /// `FilePileItem`: double-click, Return or Open. Only a listed file opens.
    OpenFile {
        path: String,
    },
    /// `FilePileItem`: "Reveal in Finder", shown as "Show in folder".
    RevealFile {
        path: String,
    },
    /// The empty Files page's button: creates the work folder and opens it.
    OpenFilesFolder,
    SelectPerry {
        id: Uuid,
    },
    SuggestionAct {
        id: Uuid,
    },
    /// `SuggestionEditor`'s save: the card with its edited body.
    SuggestionAdjust {
        id: Uuid,
        body: String,
    },
    SuggestionDismiss {
        id: Uuid,
    },
    SearchChanged {
        text: String,
    },
    Select {
        selection: Option<Selection>,
    },
    ComposerMode {
        mode: ComposerMode,
    },
    Scroll {
        thread: Uuid,
        position: ScrollPosition,
    },
    OpenHome,
    CloseHome,
    /// `CompactTargetChooser` appeared or its Refresh was pressed: the engine lists the
    /// windows and apps in `home.target_choices`.
    TargetChooserRefresh,
    /// A `CompactTargetChooser` row (`target`) or "No window" (`None`). It sets the selected
    /// thread's target, or the new conversation's when no thread is selected.
    ChooseTarget {
        target: Option<TargetHint>,
    },

    BgQueue {
        goal: String,
    },
    BgPause {
        id: String,
    },
    BgResume {
        id: String,
    },
    BgResumeAll,
    BgCancel {
        id: String,
    },
    BgDiscard {
        id: String,
    },
    BgApprove {
        id: String,
        revision: Uuid,
    },
    BgDeny {
        id: String,
        revision: Uuid,
    },
    BgApproveWorkspace {
        id: String,
        revision: Uuid,
    },
    BgUndo {
        id: String,
    },

    Wake,
    Dismiss,
    ToggleSession,
    ShowWhatsNew,
    /// The menu's "Check for Updates…".
    CheckForUpdates,
    WhatsNewDone,
    RunOnboarding {
        force: bool,
    },
    OpenOnboardingSettings,
    OpenSettings {
        page: Option<String>,
    },
    /// `PrivacySettingsPage` `.task` and app activation: read the permissions again into
    /// `SettingsSlice.permissions`.
    RefreshPermissions,
    /// `LocalBrainView`, `HomeConversationView` and `SetupBeat` `.task`, and "Find brains":
    /// `BrainController.refresh()` looks for local servers and reads the account again.
    RefreshBrain,
    /// `BrainChoiceSection` `.task` and Brain settings' "Check again":
    /// `BrainController.refreshSetupStates(using:)` looks for the coding agents again.
    RefreshSetupStates,
    /// `AppsSettingsPage.onAppear`: read the installed app skills into `SettingsSlice.skills`.
    RefreshSkills,
    /// `AppsSettingsPage.openSkillsFolder`: create the skills folder and open it.
    OpenSkillsFolder,
    /// An `AppsSettingsPage` skill toggle (`AppSkillLibrary.setEnabled`).
    SetSkillEnabled {
        id: String,
        enabled: bool,
    },
    /// `DictationSettingsPage.add`: `VoiceController.saveVoiceDictionaryEntry`.
    AddReplacement {
        spoken: String,
        replacement: String,
    },
    /// A replacement's Remove button.
    RemoveReplacement {
        spoken: String,
    },
    /// `PronunciationsCard.add`: saves the entry and says the name.
    AddPronunciation {
        written: String,
        spoken: String,
    },
    /// A pronunciation's remove button.
    RemovePronunciation {
        written: String,
    },
    /// A pronunciation's play button.
    SayPronunciation {
        written: String,
    },
    /// `SystemCalendarRow.connect`: asks the system once for calendar access.
    ConnectCalendar,
    Quit,
    ExportDiagnostics,
    /// `DiagnosticsExporter.exportActivityLog()`: save the activity log as `perry-activity.json`.
    ExportActivityLog,
    RequestCompleteErasure,

    OnbStart {
        resume: bool,
    },
    OnbSkip,
    OnbAcceptName {
        name: String,
    },
    OnbBack,
    OnbClose,
    OnbGrant {
        pane: String,
    },
    OnbIntroduceAccess,
    OnbRefreshPermissions,
    OnbBeginFirstTask {
        goal: String,
    },
    OnbChooseBrain {
        choosing: bool,
    },

    IvConfirmPronunciation,
    IvSayName,
    IvAnswer {
        text: Option<String>,
    },
    IvChooseImport {
        service: Option<MemoryService>,
    },
    IvAllowImport {
        allowed: bool,
    },
    IvCancelImport,
    IvSuspendImport,
    IvConfirmSummary,
    IvCorrect {
        text: String,
    },
    IvDraft {
        text: String,
    },
    IvToggleNote {
        id: Uuid,
    },

    PermDragBegan,
    PermDragEnded {
        accepted: bool,
    },
    PermReopenSettings,
    PermRestart,
    PermClose,

    SetModelChoice {
        choice: ModelChoice,
    },
    SetAcpAgent {
        agent: Option<AcpAgentRow>,
    },
    AddProfile {
        profile: ModelProfileRow,
        key: String,
    },
    RemoveProfile {
        id: String,
    },
    SetActiveProfile {
        id: Option<String>,
    },
    CheckProfile {
        id: String,
    },
    CheckLocalModel {
        id: String,
    },
    CancelLocalCheck {
        id: String,
    },
    ChooseLocalOffer {
        id: String,
    },
    /// `LocalBrainView`'s Download and Try again: sets up the chosen offer.
    SetUpLocalBrain,
    SignInChatGpt,
    CancelSignIn,
    SignOut,
    InstallKokoro,
    /// `ModelProfilesSection`'s "Load list": answered by `brain.profile_models`.
    ListProfileModels {
        preset_id: String,
        base_url: String,
        #[serde(default)]
        key: String,
    },
    /// `AcpAgentSection`'s "Load the list": answered by `brain.acp_registry`.
    LoadAcpRegistry,
    /// `AcpRegistryList`'s "Download and use" for the registry entry with this id.
    InstallAcpAgent {
        id: String,
    },

    ConnectorAdd {
        name: String,
        endpoint: Endpoint,
        secret: Option<ConnectorSecret>,
        /// The key or token typed with a bearer or environment secret.
        #[serde(default)]
        secret_value: Option<String>,
    },
    ConnectorReconnect {
        id: Uuid,
    },
    ConnectorRemove {
        id: Uuid,
    },
    /// `IntegrationRow.connect`: with an empty `client_id`, Perry's own client; otherwise the
    /// person's ("Use your own setup").
    IntegrationSignIn {
        service_id: String,
        #[serde(default)]
        client_id: String,
        #[serde(default)]
        client_secret: String,
    },
    IntegrationDisconnect {
        service_id: String,
    },
    /// `IntegrationRow.testConnection`.
    IntegrationTest {
        service_id: String,
    },
    /// `IntegrationRow.preview(_:)` for the quick action with this id.
    IntegrationPreview {
        service_id: String,
        action_id: String,
    },
    /// `IntegrationRow.setWrites(_:)`.
    IntegrationSetWrites {
        service_id: String,
        enabled: bool,
    },
    CancelAuthorization,

    SetPreference {
        key: PreferenceKey,
        value: serde_json::Value,
    },
    UpdateGesture {
        role: String,
        gesture: String,
    },
    /// `ShortcutRecorders.onAppear`: the engine reloads the system's reserved shortcuts.
    ShortcutRecordersShown,
    /// `ShortcutRecorders.onDisappear`: a recording row stops taking keys.
    ShortcutRecordersHidden,
    /// The row's pill or its "Custom…" chip: starts recording, or cancels the recording.
    ShortcutRecordToggle {
        role: String,
    },
    /// A preset chip, by the gesture's raw value.
    ShortcutChoosePreset {
        role: String,
        gesture: String,
    },
    ShortcutUseAnyway {
        role: String,
    },
    ShortcutPickAnother {
        role: String,
    },
    /// The settings error dialog's OK.
    ShortcutErrorDismissed,
    ShortcutCheckBegin,
    ShortcutCheckCancel,
    VoiceKeyGet {
        service: VoiceService,
    },
    VoiceKeySubmit {
        text: String,
    },
    VoiceKeyStop,
    /// `VoiceSettingsPage`'s Remove: `VoiceService.removeStoredKey`.
    VoiceKeyRemove {
        service: VoiceService,
    },
    /// A voice row on the Voice page, by `VoiceOption.id`, for the current engine.
    VoiceSelect {
        id: String,
    },
    /// `VoiceOptionRow`'s play button and the Setup voice row's sample (`VoiceController.preview`):
    /// the engine speaks a sample in the current engine with this voice, by `VoiceOption.id`. An
    /// empty id means the engine's current voice.
    VoicePreview {
        voice_id: String,
    },
    /// `RealtimeVoiceSection.save(for:)`: the key for the current realtime provider.
    RealtimeKeySave {
        key: String,
    },
    MicMeterStart {
        device_id: Option<i64>,
    },
    MicMeterStop,

    WindowShown {
        kind: WindowKind,
    },
    WindowHidden {
        kind: WindowKind,
    },
    ScaleChanged {
        device_pixel_ratio: f64,
    },
    DisplaysChanged,
}
