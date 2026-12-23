// Typed wrappers around Tauri commands (PLAN §12.2). Money is formatted in Rust;
// the frontend never does money math.
import { invoke as rawInvoke, type InvokeArgs } from '@tauri-apps/api/core';
import { logCommandError } from './diag';

// Every command goes through here, so a failure reaches the diagnostics log (§9C).
function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  return rawInvoke<T>(cmd, args).catch((e: unknown) => {
    logCommandError(cmd, e);
    // A plugin's refusal arrives as "[code] - message"; people only need the message.
    // A number box left empty never reaches Rust's own checks.
    if (typeof e === 'string' && e.startsWith('invalid args')) throw 'Fill in every number first.';
    throw typeof e === 'string' ? e.replace(/^\[[\w-]*\]\s*(-\s*)?(?=\S)/, '') : e;
  });
}

export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export interface AppInfo {
  name: string;
  version: string;
  debug: boolean;
}

export function appInfo(): Promise<AppInfo> {
  return invoke<AppInfo>('app_info');
}

export function formatPeso(centavos: number): Promise<string> {
  return invoke<string>('format_peso', { centavos });
}

export interface DbInfo {
  cipherVersion: string;
  schemaVersion: number;
  categories: number;
}

export interface LockStatus {
  biometric: boolean;
  deviceCredential: boolean;
}

export interface UnlockResult {
  ok: boolean;
  method?: 'biometric' | 'pin' | 'none' | null;
  error?: string | null;
}

export function openDb(): Promise<DbInfo> {
  return invoke<DbInfo>('open_db');
}

export function lockStatus(): Promise<LockStatus> {
  return invoke<LockStatus>('lock_status');
}

export function unlock(): Promise<UnlockResult> {
  return invoke<UnlockResult>('unlock');
}

export type StatusKey = 'win' | 'ok' | 'watch' | 'over' | 'act' | 'set' | 'learn';

export interface StatusView {
  key: StatusKey;
  icon: string;
  word: string;
}

export interface Due {
  date: string;
  dayLabel: string;
  name: string;
  amount: string;
  status: StatusView;
  note: string;
}

export interface Bar {
  label: string;
  frac: number;
  status: StatusView;
  today: boolean;
}

export interface LineItem {
  label: string;
  amount: string;
}

export interface HomeView {
  nowUnix: number;
  hasData: boolean;
  corridorLo: number[];
  corridorHi: number[];
  forecastEnd: number | null;
  usualLabel: string;
  level: number;
  periodLabel: string;
  status: StatusView;
  safeText: string;
  perDayText: string;
  forecastText: string;
  spentText: string;
  expectedText: string;
  expectedLabel: string;
  spentBp: number;
  expectedBp: number;
  liquidBp: number;
  nextPayText: string;
  setAsideText: string;
  todayStatus: StatusView;
  todayText: string;
  dayBudgetText: string;
  todayItems: LineItem[];
  leftText: string;
  leftLabel: string;
  ringBp: number;
  week: Bar[];
  autoCount: number;
  /** Payments that wait for a tap in the inbox. */
  pendingCount: number;
  lastAuto: string | null;
  chartPoints: number[];
  chartNowHour: number;
  chartBudgetFrac: number;
  chartLabel: string;
  dues: Due[];
  coachLine: string;
  payPrompt: { eventId: number; title: string; amountText: string; amountInput: string; status: StatusView } | null;
}

export function homeView(): Promise<HomeView> {
  return invoke<HomeView>('home_view');
}

export function loadDemoData(): Promise<boolean> {
  return invoke<boolean>('load_demo_data');
}

export interface Choice {
  id: number;
  label: string;
}

export interface QuickAddView {
  whenLabel: string;
  categories: Choice[];
  accounts: Choice[];
  defaultAccount: number | null;
  allAccounts: Choice[];
  fuelCategory: number | null;
  platforms: Choice[];
  tag: { key: string; label: string } | null;
}

export interface SpendPreview {
  valid: boolean;
  amountText: string;
  status: StatusView;
  todayLine: string;
  baseBp: number;
  addBp: number;
  budgetBp: number;
  coach: string;
}

export type ShareChoice = 'mine' | 'split' | 'partner';

export function quickAddView(): Promise<QuickAddView> {
  return invoke<QuickAddView>('quick_add_view');
}

export function previewSpend(amountText: string, share: ShareChoice): Promise<SpendPreview> {
  return invoke<SpendPreview>('preview_spend', { amountText, share });
}

export function addExpense(input: {
  amountText: string;
  categoryId: number;
  accountId: number;
  share: ShareChoice;
  note?: string | null;
  tagKey?: string | null;
  place?: string | null;
  fuel?: { litersText: string; odometerText: string; fullTank: boolean } | null;
  online?: {
    platformId: number;
    shippingText: string;
    discountText: string;
    cod: boolean;
    bnpl: { installmentText: string; term: number } | null;
  } | null;
}): Promise<'spent' | 'cod'> {
  return invoke<'spent' | 'cod'>('add_expense', { input });
}

export function addTransfer(amountText: string, from: number, to: number): Promise<number> {
  return invoke<number>('add_transfer', { amountText, from, to });
}

export function codDelivered(orderId: number): Promise<void> {
  return invoke<void>('cod_delivered', { orderId });
}

export function codCancelled(orderId: number): Promise<void> {
  return invoke<void>('cod_cancelled', { orderId });
}

export interface LoanRow {
  id: number;
  lender: string;
  purpose: string;
  installment: string;
  dueDay: number;
  rateText: string | null;
  mono: string;
  name: string;
  sub: string;
  left: string;
  paidBp: number;
  paid: string;
  ends: string;
}

export interface LoansView {
  hasLoans: boolean;
  burdenBp: number;
  burdenText: string;
  burdenStatus: StatusView;
  paymentsLine: string;
  splitLine: string;
  debtFreeText: string;
  debtFreeSub: string;
  loans: LoanRow[];
  payAccounts: Choice[];
  cards: Choice[];
}

export function loansView(): Promise<LoansView> {
  return invoke<LoansView>('loans_view');
}

export interface TodayView {
  title: string;
  date: string;
  prevDate: string;
  nextDate: string | null;
  titleSub: string;
  spentText: string;
  status: StatusView;
  overText: string;
  needsBp: number;
  wantsBp: number;
  motoBp: number;
  budgetBp: number;
  needsText: string;
  wantsText: string;
  motoText: string;
  hours: number[];
  pickup: { title: string; shareText: string; chips: string[] } | null;
  pickupPrompt: 'ask' | 'no_spend' | null;
  weekend: boolean;
  outingBudgetText: string | null;
  outingBudgetStatus: StatusView | null;
  owedText: string | null;
  owedSub: string;
  timeline: { time: string; name: string; sub: string; amount: string }[];
}

export function todayView(date: string | null = null): Promise<TodayView> {
  return invoke<TodayView>('today_view', { date });
}

export function pickupNothingBought(): Promise<void> {
  return invoke<void>('pickup_nothing_bought');
}

export interface CardRow {
  id: number;
  name: string;
  digits: string;
  balance: string;
  limitLine: string;
  utilBp: number;
  utilStatus: StatusView;
  dueLine: string;
  dueShort: string;
  dueIn: string;
  statementLine: string;
  lastStatus: StatusView;
  lastWord: string;
  minimum: string;
  options: { label: string; name: string; outcome: string; timeText: string; interestText: string; pathBp: number[] }[];
  installments: { mono: string; name: string; sub: string; amount: string }[];
}

export interface CardsView {
  totalOwed: string;
  utilBp: number;
  utilText: string;
  utilStatus: StatusView;
  limitText: string;
  interestLabel: string;
  interest: string | null;
  counts: { text: string; status: StatusView }[];
  ranks: { name: string; sub: string; rate: string; status: StatusView }[];
  cards: CardRow[];
}

export function cardsView(): Promise<CardsView> {
  return invoke<CardsView>('cards_view');
}

export interface TxRow {
  id: number;
  editable: boolean;
  refundOrderId: number | null;
  categoryId: number | null;
  accountId: number;
  amountText: string;
  note: string;
  time: string;
  name: string;
  sub: string;
  amount: string;
  flow: 'out' | 'in' | 'move';
}

export interface TransactionsView {
  groups: Choice[];
  accounts: Choice[];
  pendingCod: { id: number; label: string; amount: string }[];
  days: { label: string; total: string; rows: TxRow[] }[];
}

export function transactionsView(group: string | null, account: number | null = null, days: number | null = null): Promise<TransactionsView> {
  return invoke<TransactionsView>('transactions_view', { group, account, days });
}

export function updateExpense(id: number, amountText: string, categoryId: number, accountId: number, note: string | null): Promise<void> {
  return invoke<void>('update_expense', { id, amountText, categoryId, accountId, note });
}

export function deleteTransaction(id: number): Promise<void> {
  return invoke<void>('delete_transaction', { id });
}

export function markIncomeReceived(eventId: number, amountText: string): Promise<void> {
  return invoke<void>('mark_income_received', { eventId, amountText });
}

/** A late pay that is already in the entered balance: stop asking, add nothing. */
export function skipIncome(eventId: number): Promise<void> {
  return invoke<void>('skip_income', { eventId });
}

export interface PayInput {
  startDay: number;
  endDay: number;
  amountText: string;
}

export interface LoanInput {
  kind: string;
  lender: string;
  purpose: string | null;
  installmentText: string;
  frequency: string;
  dueDay: number;
  term: number;
  left: number;
  cardAccountId?: number | null;
}

export interface OnboardingInput {
  payrolls: PayInput[];
  incentive: PayInput | null;
  accounts: { name: string; kind: string; balanceText: string; purpose: string; insured: boolean }[];
  payrollAccount: number;
  cards: CardInput[];
  loans: LoanInput[];
  motorcycle: string;
  motorcycleLoan: LoanInput | null;
  essentialsText: string;
}

export function needsOnboarding(): Promise<boolean> {
  return invoke<boolean>('needs_onboarding');
}

export function finishOnboarding(input: OnboardingInput): Promise<void> {
  return invoke<void>('finish_onboarding', { input });
}

export interface AccountRow {
  id: number;
  name: string;
  kind: string;
  purpose: string;
  insured: boolean;
  balance: string;
  warn: string | null;
  rateText: string | null;
  rateStale: boolean;
  pockets: { id: number; name: string; target: string | null }[];
}

export interface ScheduleRow {
  id: number;
  name: string;
  suggestion: string | null;
  suggestStart: number;
  suggestEnd: number;
  suggestAmount: string;
  startDay: number;
  endDay: number;
  amount: string;
  line: string;
}

export interface SettingsView {
  accounts: AccountRow[];
  schedules: ScheduleRow[];
  bills: { id: number; name: string; categoryId: number; amount: string; dueDay: number; line: string }[];
  billCategories: Choice[];
  billSuggestions: { name: string; amountText: string; dueDay: number; categoryId: number; line: string }[];
  groups: { key: string; name: string; categories: { id: number; name: string; kind: string; active: boolean }[] }[];
}

export function settingsView(): Promise<SettingsView> {
  return invoke<SettingsView>('settings_view');
}

export function updateAccount(id: number, name: string, purpose: string, insured: boolean): Promise<void> {
  return invoke<void>('update_account', { id, name, purpose, insured });
}

export function addAccount(name: string, kind: string, purpose: string, insured: boolean, balanceText: string): Promise<number> {
  return invoke<number>('add_account', { name, kind, purpose, insured, balanceText });
}

export function archiveAccount(id: number): Promise<void> {
  return invoke<void>('archive_account', { id });
}

export function updateSchedule(id: number, startDay: number, endDay: number, amountText: string): Promise<void> {
  return invoke<void>('update_schedule', { id, startDay, endDay, amountText });
}

export function setCategoryActive(id: number, active: boolean): Promise<void> {
  return invoke<void>('set_category_active', { id, active });
}

export interface GoalsView {
  level: number;
  levelLabel: string;
  kicker: string;
  title: string;
  ringBp: number;
  pctText: string;
  ringCaption: string;
  amountText: string | null;
  amountOf: string | null;
  sub: string;
  chips: string[];
  level0: { daysLogged: number; daysText: string; debtsText: string; debtsConfirmed: boolean; complete: boolean } | null;
  savings: { nowText: string; status: StatusView; targetText: string; targetHeightBp: number; months: { label: string; text: string; heightBp: number; onTarget: boolean }[] } | null;
  transfer: { toAccount: number; amountText: string; label: string } | null;
  milestones: { title: string; sub: string }[];
  baselineTitle: string;
  baseline: { label: string; pctText: string; bp: number; amount: string }[];
  baselineNote: string;
  levels: { ordinal: number; title: string; goal: string; detail: string; unlock: string; state: 'done' | 'now' | 'next' | 'locked'; stateLabel: string }[];
  onTrackText: string;
  offerText: string | null;
  canSkip: boolean;
  refill: { asking: boolean; title: string; line: string; bp: number } | null;
  rolloverText: string | null;
  skipTokens: number;
  paused: boolean;
}

export function goalsView(): Promise<GoalsView> {
  return invoke<GoalsView>('goals_view');
}

export function confirmDebts(): Promise<void> {
  return invoke<void>('confirm_debts');
}

export interface CardInput {
  issuer: string;
  lastDigits: string | null;
  limitText: string;
  statementDay: number;
  dueDay: number;
  balanceText: string;
}

export function addCard(input: CardInput): Promise<number> {
  return invoke<number>('add_card', { input });
}

export function addLoan(input: LoanInput): Promise<number> {
  return invoke<number>('add_loan', { input });
}

export function updateLoan(id: number, lender: string, purpose: string, installmentText: string, dueDay: number): Promise<void> {
  return invoke<void>('update_loan', { id, lender, purpose, installmentText, dueDay });
}

export function payInstallment(loanId: number, accountId: number, amountText: string): Promise<void> {
  return invoke<void>('pay_installment', { loanId, accountId, amountText });
}

export function markLoanPaid(loanId: number): Promise<void> {
  return invoke<void>('mark_loan_paid', { loanId });
}

export function refundOrder(orderId: number, amountText: string): Promise<void> {
  return invoke<void>('refund_order', { orderId, amountText });
}

export interface InsightsView {
  targetsTitle: string;
  targets: { name: string; valueText: string; goalText: string; status: StatusView; fillBp: number; markBp: number }[];
  heatTitle: string;
  heat: { day: number; status: StatusView | null; today: boolean; tip: string }[];
  bullets: { name: string; spent: string; budget: string; status: StatusView; fillBp: number; tickBp: number; endBp: number; watchBp: number; overBp: number; note: string }[];
  paceNote: string;
  rangeText: string;
  totalText: string;
  parts: { name: string; pct: number; pctText: string; amount: string }[];
  status: StatusView;
  note: string;
}

export function insightsView(range: 'period' | 'month' | 'year'): Promise<InsightsView> {
  return invoke<InsightsView>('insights_view', { range });
}

export interface PaydayPlan {
  title: string;
  payText: string;
  lines: { label: string; sub: string; amount: string; status: StatusView }[];
  unassigned: string;
  coach: string;
}

export function paydayPlan(eventId: number): Promise<PaydayPlan> {
  return invoke<PaydayPlan>('payday_plan', { eventId });
}

export function settleShared(): Promise<void> {
  return invoke<void>('settle_shared');
}

export function syncReminders(): Promise<number> {
  return invoke<number>('sync_reminders');
}

export function allowNotifications(): Promise<void> {
  return invoke<void>('allow_notifications');
}

export function saveBill(id: number | null, name: string, categoryId: number, amountText: string, dueDay: number): Promise<number> {
  return invoke<number>('save_bill', { id, name, categoryId, amountText, dueDay });
}

export function removeBill(id: number): Promise<void> {
  return invoke<void>('remove_bill', { id });
}

export interface MotoView {
  name: string;
  odometerText: string;
  services: { id: number; name: string; renewal: boolean; fundText: string | null; dueText: string; status: StatusView }[];
}

export function motoView(): Promise<MotoView | null> {
  return invoke<MotoView | null>('moto_view');
}

export function serviceDone(id: number): Promise<void> {
  return invoke<void>('service_done', { id });
}

export function setRate(id: number, rateText: string): Promise<void> {
  return invoke<void>('set_rate', { id, rateText });
}

export function addPocket(accountId: number, name: string, targetText: string): Promise<number> {
  return invoke<number>('add_pocket', { accountId, name, targetText });
}

export function removePocket(id: number): Promise<void> {
  return invoke<void>('remove_pocket', { id });
}

export function addSideIncome(amountText: string, accountId: number, kind: string, note: string | null): Promise<number> {
  return invoke<number>('add_side_income', { amountText, accountId, kind, note });
}

export function setBorrowed(loanId: number, amountText: string): Promise<void> {
  return invoke<void>('set_borrowed', { loanId, amountText });
}

export function addStatement(cardId: number, balanceText: string, minimumText: string): Promise<void> {
  return invoke<void>('add_statement', { cardId, balanceText, minimumText });
}

export function acceptSmallerStep(): Promise<void> {
  return invoke<void>('accept_smaller_step');
}

export function setServiceAmount(id: number, amountText: string): Promise<void> {
  return invoke<void>('set_service_amount', { id, amountText });
}

export interface InboxRow {
  capture: number;
  title: string;
  sub: string;
  amount: string;
  categoryId: number | null;
  accountId: number | null;
}

export function ingestCapture(source: 'notification' | 'sms' | 'share', sender: string, text: string): Promise<'auto' | 'pending' | 'duplicate' | 'ignored'> {
  return invoke('ingest_capture', { source, sender, text });
}

export function inboxView(): Promise<{ auto: InboxRow[]; pending: InboxRow[] }> {
  return invoke('inbox_view');
}

export function undoAuto(capture: number): Promise<void> {
  return invoke<void>('undo_auto', { capture });
}

export function confirmCapture(capture: number, categoryId: number, accountId: number): Promise<void> {
  return invoke<void>('confirm_capture', { capture, categoryId, accountId });
}

export function ignoreCapture(capture: number): Promise<void> {
  return invoke<void>('ignore_capture', { capture });
}

export function drainCaptures(): Promise<[number, number, number]> {
  return invoke<[number, number, number]>('drain_captures');
}

export function allowSmsCapture(): Promise<void> {
  return invoke<void>('allow_sms_capture');
}

export function captureStatus(): Promise<{ notifications: boolean; sms: boolean }> {
  return invoke('capture_status');
}

export function openCaptureSettings(): Promise<void> {
  return invoke<void>('open_capture_settings');
}

export function parseQuickText(text: string): Promise<{ amountText: string; categoryId: number | null; categoryLabel: string | null; accountId: number | null; share: ShareChoice; litersText: string | null; note: string; byModel: string[] }> {
  return invoke('parse_quick_text', { text });
}

export interface DraftItem {
  amountText: string;
  amountDisplay: string;
  categoryId: number | null;
  categoryLabel: string | null;
  accountId: number | null;
  share: ShareChoice;
  litersText: string | null;
  note: string;
}

export interface AskReply {
  text: string;
  /** A spend typed in the chat, to check in Quick add before it is saved. */
  draft: string | null;
  /** The spends read from it; saved only when the user taps Log or says yes. */
  items: DraftItem[];
  /** The draft this turn said yes or no to, and whether it was logged. */
  answered: string | null;
  logged: boolean;
}

/** Saves a draft from the conversation (the user tapped Log). Returns how many were saved. */
export function logDraft(phrase: string): Promise<number> {
  return invoke<number>('log_draft', { phrase });
}

// ---- Live voice (PLAN §9A.5) ----

export type VoiceEvent =
  | { type: 'state'; state: 'connecting' | 'listening' | 'hearing' | 'thinking' | 'speaking' | 'muted' }
  | { type: 'level'; level: number }
  | { type: 'partial'; text: string }
  | { type: 'me'; turn: number; text: string }
  | { type: 'sentence'; turn: number; text: string }
  | { type: 'reply'; turn: number; reply: AskReply; cut: boolean }
  | { type: 'engine'; ears?: string; mouth?: string }
  | { type: 'error'; message: string }
  | { type: 'ended'; why: string }
  | { type: 'interrupted' | 'engine_down' | 'timing' | 'mic' };

export interface VoiceStatus {
  hasKey: boolean;
  offlineSpeech: boolean;
  usage: { usedText: string; costText: string; capInput: string; overCap: boolean };
}

export const voiceStart = () => invoke<void>('voice_start');
export const voiceStop = () => invoke<void>('voice_stop');
export const voiceMute = (muted: boolean) => invoke<void>('voice_mute', { muted });
export const voiceStatus = () => invoke<VoiceStatus>('voice_status');
export const voiceSetKey = (key: string) => invoke<void>('voice_set_key', { key });
export const voiceClearKey = () => invoke<void>('voice_clear_key');
export const voiceSetCap = (text: string) => invoke<void>('voice_set_cap', { text });

export function ask(text: string): Promise<AskReply> {
  return invoke<AskReply>('ask', { text });
}

// ---- On-device model (PLAN §9A.2) ----

export interface ModelRow {
  key: string;
  name: string;
  role: 'text' | 'vision';
  sizeText: string;
  status: 'absent' | 'downloading' | 'paused' | 'ready' | 'failed';
  progressBp: number;
  active: boolean;
}

export interface ModelsView {
  rows: ModelRow[];
  loaded: string | null;
  note: string;
}

export interface ModelProgress {
  key: string;
  progressBp: number;
  status: 'downloading' | 'ready' | 'paused' | 'failed';
  message: string | null;
}

export function modelsView(): Promise<ModelsView> {
  return invoke<ModelsView>('models_view');
}

export function downloadModel(key: string): Promise<void> {
  return invoke<void>('download_model', { key });
}

export function pauseDownload(): Promise<void> {
  return invoke<void>('pause_download');
}

export function removeModel(key: string): Promise<void> {
  return invoke<void>('remove_model', { key });
}

export function useModel(key: string): Promise<void> {
  return invoke<void>('use_model', { key });
}

export function coachWhy(): Promise<string> {
  return invoke<string>('coach_why');
}

// ---- Receipts (PLAN §9A.3) ----

export interface ReceiptBucket {
  categoryId: number | null;
  label: string;
  amountText: string;
  amountInput: string;
}

export interface ReceiptDraft {
  merchant: string;
  date: string | null;
  dateInput: string;
  today: string;
  totalText: string;
  discountText: string | null;
  items: { row: number; name: string; qty: number; amountText: string; categoryId: number | null }[];
  buckets: ReceiptBucket[];
  bad: ('total' | 'items' | 'vat' | 'change' | 'date' | 'fuel')[];
  tagKey: string | null;
  fuelText: string | null;
  accountId: number | null;
}

export function receiptDraft(text: string): Promise<ReceiptDraft> {
  return invoke<ReceiptDraft>('receipt_draft', { text });
}

export interface ScanView {
  cancelled: boolean;
  text: string;
  draft: ReceiptDraft | null;
  source: string;
  steps: string[];
}

/** Opens the Document Scanner ('scan') or the photo picker ('pick'); OCR + vision chain in Rust. */
export function scanReceipt(from: 'scan' | 'pick'): Promise<ScanView> {
  return invoke<ScanView>('scan_receipt', { from });
}

export function saveReceipt(input: { text: string; merchant: string; accountId: number; buckets: { categoryId: number; amountText: string }[]; tagKey: string | null; date?: string; source?: string; corrected?: boolean }): Promise<number> {
  return invoke<number>('save_receipt', { input });
}

// Diagnostics log (PLAN §9C).
// Event fields keep the export's snake_case names (events.jsonl).
export interface DiagRow {
  id: number;
  at_ms: number;
  session: string;
  app_version: string;
  git_commit: string;
  build: string;
  feature: string;
  stage: string;
  status: string;
  model?: string;
  duration_ms?: number;
  error_kind?: string;
  message?: string;
  backtrace?: string;
  data?: unknown;
  text?: unknown;
}

export interface DiagFacets {
  features: string[];
  models: string[];
  statuses: string[];
  count: number;
  bytes: number;
  errors: number;
}

export interface DiagView {
  rows: DiagRow[];
  facets: DiagFacets;
}

export interface DiagFilter {
  feature?: string;
  model?: string;
  status?: string;
  limit?: number;
}

export interface DiagExported {
  file: string;
  bytes: number;
  events: number;
  debugCopy?: string | null;
  shared: boolean;
}

export function diagView(filter: DiagFilter): Promise<DiagView> {
  return invoke<DiagView>('diag_view', { filter });
}

export function diagClear(): Promise<number> {
  return invoke<number>('diag_clear');
}

export function diagExport(includeText: boolean, share: boolean): Promise<DiagExported> {
  return invoke<DiagExported>('diag_export', { includeText, share });
}

// ---- Reports, backup and files (PLAN §9, §10 Phase 3) ----

export interface ReportBar { label: string; text: string; bp: number }
type S = { key: StatusKey; icon: string; word: string };

export interface ReportsView {
  months: {
    label: string; partial: boolean; income: string; spent: string;
    needsBp: number; motoBp: number; wantsBp: number; loansBp: number;
    needs: string; moto: string; wants: string; loans: string; saved: string;
    burdenText: string; burdenStatus: S; savingsRateText: string;
  }[];
  monthNote: string;
  incomeMix: ReportBar[];
  pay: { label: string; text: string; status: S }[];
  payNote: string;
  week: ReportBar[];
  weekNote: string;
  outings: { name: string; countText: string; averageText: string; freeText: string; trendText: string; parts: ReportBar[]; places: ReportBar[] }[];
  moto: { monthText: string; parts: ReportBar[]; economyText: string; warning: string | null; prices: ReportBar[] } | null;
  online: { shareText: string; platforms: ReportBar[]; months: ReportBar[]; shippingText: string; pendingText: string | null; top: ReportBar[]; spikeText: string | null } | null;
  funds: { name: string; text: string; bp: number }[];
}

export interface PayoffView {
  freed: { when: string; name: string; freed: string; bp: number; soFar: string }[];
  plans: { name: string; what: string; doneText: string; when: string | null; interestText: string; savesText: string | null; order: string[] }[];
  note: string;
}

export interface AnnualView {
  year: number;
  years: number[];
  income: { name: string; amount: string }[];
  incomeTotal: string;
  spending: { name: string; amount: string }[];
  spendingTotal: string;
  saved: string;
  note: string;
}

export interface FileDone { saved: boolean; name: string; detail: string }
export interface BackupContents { transactions: number; accounts: number; loans: number; rangeText: string }
export interface ImportView {
  rows: { line: number; dateText: string; description: string; amountText: string; flow: 'out' | 'in'; categoryId: number | null; duplicate: boolean; include: boolean }[];
  notes: string[];
  accounts: { id: number; label: string }[];
  categories: { id: number; label: string }[];
}

export const reportsView = () => invoke<ReportsView>('reports_view');
export const payoffView = (extraText: string) => invoke<PayoffView | null>('payoff_view', { extraText });
export const annualView = (year: number | null) => invoke<AnnualView>('annual_view', { year });
export const backupStatus = () => invoke<string>('backup_status');
export const backupCreate = (password: string) => invoke<FileDone>('backup_create', { password });
export const backupPick = () => invoke<string | null>('backup_pick');
export const backupInspect = (password: string) => invoke<BackupContents>('backup_inspect', { password });
export const backupRestore = (password: string) => invoke<string>('backup_restore', { password });
export const csvExport = (year: number | null) => invoke<FileDone>('csv_export', { year });
export const csvPick = () => invoke<string | null>('csv_pick');
export const csvPreview = (accountId: number | null, flip: boolean) => invoke<ImportView>('csv_preview', { accountId, flip });
export const csvImport = (accountId: number, flip: boolean, choices: { line: number; categoryId: number | null }[]) => invoke<number>('csv_import', { accountId, flip, choices });

// ---- Around the goal ladder, and ways in from outside the app ----

export interface Celebration { key: string; title: string; line: string }
export const nextCelebration = () => invoke<Celebration | null>('next_celebration');
export const celebrationSeen = (key: string) => invoke<void>('celebration_seen', { key });
export const spendSkipToken = () => invoke<void>('use_skip');
export const stopRollover = () => invoke<void>('stop_rollover');
export const answerRefill = (reason: string) => invoke<void>('answer_refill', { reason });
/** What the tile, the widget or a notification asked to open. */
export const takeOpen = () => invoke<'talk' | 'add' | null>('take_open');
