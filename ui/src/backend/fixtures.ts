/**
 * Invented data sets for the mock engine: someone who writes emails, code and messages.
 * - `courant`: an ordinary week;
 * - `extreme`: what breaks a layout (2 800-word dictation, 100-character word, endless app name, 300 dictionary
 *   words, emoji, German);
 * - `vide`: first launch.
 * No real dictation and no real name here.
 */
import type { AppRule, AppState, HistoryEntry, LifetimeStats, ModelInfo, ReviewState, Settings, Snippet, SystemInfo, WordFix } from './contract';

export type DataSet = 'courant' | 'extreme' | 'vide';

let seq = 0;
/** Stable uppercase UUID-like ids, so screenshots are reproducible. */
const id = (prefix: string) => `${prefix}${(++seq).toString(16).padStart(8, '0').toUpperCase()}-0000-4000-8000-000000000000`.slice(0, 36);

const iso = (d: Date) => d.toISOString().replace(/\.\d{3}Z$/, 'Z');
const ago = (now: Date, minutes: number) => iso(new Date(now.getTime() - minutes * 60_000));

function entry(now: Date, minutes: number, e: Partial<HistoryEntry> & Pick<HistoryEntry, 'text'>): HistoryEntry {
  return {
    id: id('E'),
    date: ago(now, minutes),
    app: '',
    raw: e.text.toLowerCase(),
    seconds: 6,
    latency: 0.6,
    engine: 'Règles',
    command: false,
    ...e,
  };
}

const defaultAppRules = (): AppRule[] => [
  ['com.microsoft.VSCode', 'Visual Studio Code', 'code'],
  ['com.todesktop.230313mzl4w4u92', 'Cursor', 'code'],
  ['com.apple.Terminal', 'Terminal', 'code'],
  ['com.mitchellh.ghostty', 'Ghostty', 'code'],
  ['com.anthropic.claudefordesktop', 'Claude', 'code'],
  ['com.openai.chat', 'ChatGPT', 'code'],
  ['net.whatsapp.WhatsApp', 'WhatsApp', 'chat'],
  ['com.apple.MobileSMS', 'Messages', 'chat'],
  ['com.tinyspeck.slackmacgap', 'Slack', 'chat'],
  ['ru.keepcoder.Telegram', 'Telegram', 'chat'],
  ['com.hnc.Discord', 'Discord', 'chat'],
  ['com.apple.mail', 'Mail', 'email'],
  ['com.microsoft.Outlook', 'Outlook', 'email'],
  ['com.readdle.smartemail-Mac', 'Spark', 'email'],
].map(([bundleID, name, style]) => ({ id: id('A'), bundleID: bundleID!, name: name!, style: style as AppRule['style'] }));

function baseSettings(): Settings {
  return {
    hotkey: 'fn',
    appearance: 'system',
    language: 'fr',
    engine: 'claudeCode',
    polishEngine: 'claudeCode',
    aiForStyle: { code: false, chat: true, email: true, neutral: true },
    vocabulary: [],
    fixes: [],
    snippets: [],
    appRules: [],
    sounds: true,
    duckVolume: true,
    smartSpacing: true,
    keepClipboard: true,
    spokenCommands: true,
    localURL: 'http://127.0.0.1:8179/v1/chat/completions',
    localModel: 'local',
    polishForStyle: { email: true },
    autoLearn: true,
    idlePill: true,
    autoReview: true,
    seededDefaults: 2,
    transcriptionModel: 'auto',
    interfaceLanguage: 'system',
  };
}

const models = (): ModelInfo[] => [
  // Measured on a Mac with its graphics processor: Grand 0.56 s for a 6 s dictation.
  { id: 'large', installed: true, sizeMB: 547, speed: 11 },
  { id: 'medium', installed: false, sizeMB: 514, speed: null },
  { id: 'small', installed: true, sizeMB: 181, speed: 30 },
];

export function system(platform: 'macos' | 'windows', glass: boolean): SystemInfo {
  const mac = platform === 'macos';
  return {
    platform,
    osVersion: mac ? 'macOS 26.1' : 'Windows 11 24H2',
    version: '2.0.0 (1)',
    locale: 'fr-FR',
    glass: mac && glass,
    shortcuts: mac
      ? { primary: 'cmd', pasteLast: ['ctrl', 'cmd', 'V'], cancel: ['escape'] }
      : { primary: 'ctrl', pasteLast: ['alt', 'shift', 'V'], cancel: ['escape'] },
    hotkeys: mac
      ? [
          { id: 'fn', keys: ['fn'], commandModifier: 'ctrl' },
          { id: 'rightOption', keys: ['rightOption'], commandModifier: 'ctrl' },
          { id: 'rightCommand', keys: ['rightCommand'], commandModifier: 'ctrl' },
          { id: 'rightControl', keys: ['rightControl'], commandModifier: 'option' },
        ]
      : [
          { id: 'ctrlWin', keys: ['ctrl', 'win'], commandModifier: 'shift' },
          { id: 'rightControl', keys: ['rightControl'], commandModifier: 'shift' },
        ],
    permissions: mac ? ['microphone', 'accessibility'] : ['microphone'],
    microphones: [
      { uid: 'builtin', name: mac ? 'Micro MacBook Pro' : 'Réseau de microphones' },
      { uid: 'usb-1', name: 'Shure MV7+' },
    ],
    models: models(),
    autoModel: 'large',
    recordingsKept: 30,
    launchAtLogin: true,
    claudeCode: true,
    apiKeySet: false,
  };
}

// ─── courant ────────────────────────────────────────────────────────────────────────────────────────────────

function courantHistory(now: Date): HistoryEntry[] {
  const day = 60 * 24;
  const list: HistoryEntry[] = [
    entry(now, 4, { app: 'Mail', style: 'email', seconds: 18, latency: 2.2, engine: 'Claude (abonnement)', ia: 'appliquée',
      raw: "bonjour margaux merci pour ton retour sur la maquette je regarde les deux points cet après-midi et je te renvoie une version demain matin bonne journée",
      text: "Bonjour Margaux,\n\nMerci pour ton retour sur la maquette. Je regarde les deux points cet après-midi et je te renvoie une version demain matin.\n\nBonne journée," }),
    entry(now, 9, { app: 'Visual Studio Code', style: 'code', seconds: 11, latency: 0.5,
      text: "Ajoute un test pour le cas où la liste est vide, et vérifie que la fonction renvoie zéro au lieu de planter." }),
    entry(now, 12, { app: 'Visual Studio Code', style: 'code', seconds: 7, latency: 0.4,
      text: "Renomme fetchUsers en loadUsers partout dans le dossier api." }),
    entry(now, 26, { app: 'Slack', style: 'chat', seconds: 5, latency: 1.9, engine: 'Claude (abonnement)', ia: 'appliquée',
      text: "Je suis en réunion jusqu'à 15 h, je te rappelle juste après." }),
    entry(now, 41, { app: 'Notes', style: 'neutral', seconds: 34, latency: 2.4, engine: 'Claude (abonnement)', ia: 'appliquée',
      text: "Idées pour la rentrée : refaire la page tarifs, écrire un article sur la migration vers Postgres, demander à Théo s'il peut reprendre le support le vendredi. Penser aussi à renouveler le nom de domaine avant la fin du mois, et à relancer le cabinet comptable pour la clôture." }),
    entry(now, 58, { app: 'Visual Studio Code', style: 'code', seconds: 9, latency: 0, engine: 'Annulée',
      text: "On garde la version actuelle du composant et on verra la semaine prochaine pour" }),
    entry(now, 73, { app: 'Notes', style: 'neutral', seconds: 2, latency: 2.6, engine: 'Claude (abonnement)', command: true,
      raw: 'traduis en anglais', text: "Let's keep the current version and look at it again next week." }),
    entry(now, day + 30, { app: 'WhatsApp', style: 'chat', seconds: 4, latency: 0.5, text: 'Ça marche, à ce soir !' }),
    entry(now, day + 95, { app: 'Mail', style: 'email', seconds: 22, latency: 3.1, engine: 'Claude (abonnement)', ia: 'écartée (réponse au lieu d\'une correction)',
      raw: "tu peux me renvoyer la facture de novembre avec la bonne adresse merci",
      text: "tu peux me renvoyer la facture de novembre avec la bonne adresse merci" }),
    entry(now, day + 140, { app: 'Visual Studio Code', style: 'code', seconds: 14, latency: 0.6,
      text: "Le build casse parce que la variable d'environnement DATABASE_URL n'est pas définie dans la CI." }),
    entry(now, day + 180, { app: 'Google Chrome', style: 'neutral', seconds: 8, latency: 1.8, engine: 'Claude (abonnement)', ia: 'appliquée',
      text: 'Comment configurer un proxy inverse avec Caddy pour deux sous-domaines ?' }),
    entry(now, day * 2 + 60, { app: 'Slack', style: 'chat', seconds: 6, latency: 2.0, engine: 'Claude (abonnement)', ia: 'appliquée',
      text: "Bien reçu, je m'en occupe demain matin." }),
    entry(now, day * 2 + 120, { app: '', seconds: 140, latency: 0, engine: 'Retranscription',
      text: "Compte rendu de l'appel avec l'équipe produit : on décale la sortie d'une semaine, le temps de finir les tests sur Windows." }),
  ];
  const apps: [string, string][] = [['Visual Studio Code', 'code'], ['Mail', 'email'], ['Slack', 'chat'], ['Notes', 'neutral']];
  const texts = [
    'Peux-tu regarder la pull request quand tu as un moment ?',
    "Merci pour l'invitation, je serai là jeudi.",
    'Ajoute une ligne dans le changelog pour la correction du fuseau horaire.',
    "On peut décaler le point de demain à 10 h ?",
    'Pense à exporter les chiffres du mois avant vendredi.',
  ];
  for (let i = 0; i < 28; i++) {
    const [app, style] = apps[i % apps.length]!;
    list.push(entry(now, day * (3 + Math.floor(i / 6)) + (i % 6) * 47, { app, style, seconds: 4 + (i % 7) * 2, latency: 0.4 + (i % 5) / 10, text: texts[i % texts.length]! }));
  }
  return list;
}

function courantSettings(): Settings {
  const s = baseSettings();
  s.vocabulary = ['Margaux', 'Théo', 'Postgres', 'Kubernetes', 'Caddy', 'Figma', 'Notion', 'Linear', 'Vercel', 'TypeScript',
    'GraphQL', 'Supabase', 'Tailwind', 'Raycast', 'Wispr Flow', 'Whisper', 'Claude', 'Claude Code', 'Anthropic', 'OAuth',
    'Stripe', 'Sentry', 'Grafana', 'Datadog'];
  s.fixes = [
    { id: id('F'), from: 'Post grès', to: 'Postgres', learned: true, source: 'retouche' },
    { id: id('F'), from: 'Cubernetes', to: 'Kubernetes', learned: true, source: 'revue' },
    { id: id('F'), from: 'Margot', to: 'Margaux', learned: true, source: 'historique' },
    { id: id('F'), from: 'Cloud Code', to: 'Claude Code' },
    { id: id('F'), from: 'Whisper Flow', to: 'Wispr Flow' },
    { id: id('F'), from: 'Super base', to: 'Supabase' },
    { id: id('F'), from: 'graph QL', to: 'GraphQL' },
  ] satisfies WordFix[];
  s.snippets = [
    { id: id('S'), trigger: 'mon adresse', text: '12 rue des Lilas, 33000 Bordeaux' },
    { id: id('S'), trigger: 'ma signature', text: 'Bonne journée,\nCamille' },
    { id: id('S'), trigger: 'lien agenda', text: 'https://cal.example.com/camille/30min' },
  ] satisfies Snippet[];
  s.appRules = defaultAppRules();
  return s;
}

function courantReview(now: Date): ReviewState {
  return {
    lastRun: ago(now, 60 * 7),
    lastSummary: '3 appris automatiquement, 2 à valider.',
    items: [
      { id: id('R'), kind: 'correction', from: 'Grafanna', to: 'Grafana', reason: 'Vu dans deux dictées sur les tableaux de bord.', example: 'ouvre le tableau Grafanna de la prod', confidence: 'moyenne', status: 'proposée', date: ago(now, 60 * 7) },
      { id: id('R'), kind: 'mot', from: null, to: 'Datadog', reason: 'Nom de service cité trois fois.', example: 'les alertes Datadog de cette nuit', confidence: 'moyenne', status: 'proposée', date: ago(now, 60 * 7) },
      { id: id('R'), kind: 'correction', from: 'Cubernetes', to: 'Kubernetes', reason: 'Vu 4 fois.', example: null, confidence: 'haute', status: 'appliquée', date: ago(now, 60 * 7) },
      { id: id('R'), kind: 'mot', from: null, to: 'Sentry', reason: 'Vu 3 fois.', example: null, confidence: 'haute', status: 'appliquée', date: ago(now, 60 * 31) },
      { id: id('R'), kind: 'correction', from: 'Stripes', to: 'Stripe', reason: 'Vu 2 fois.', example: null, confidence: 'haute', status: 'appliquée', date: ago(now, 60 * 55) },
    ],
  };
}

// ─── extreme ────────────────────────────────────────────────────────────────────────────────────────────────

function extremeHistory(now: Date, rows: number): HistoryEntry[] {
  const long = Array.from({ length: 140 }, (_, i) => `Phrase numéro ${i + 1} d'une très longue dictée sur la campagne de fin d'année, les budgets et les photos du catalogue.`).join(' ');
  const unbreakable = 'anticonstitutionnellement'.repeat(4);
  const link = 'https://dashboard.example.com/projects/atlas/deployments/8273645182736?tab=logs&filter=errors';
  const german = 'Die Donaudampfschifffahrtsgesellschaftskapitänsmütze hat die Rechnung für die Geschwindigkeitsbegrenzung geschickt.';
  const list: HistoryEntry[] = [
    entry(now, 1, { app: 'Code', raw: 'ok', text: 'Ok.', seconds: 0.6, latency: 0.31, style: 'code' }),
    entry(now, 3, { app: "Visual Studio Code - Insiders (profil de test avec un nom d'application vraiment très long)", raw: long.toLowerCase(), text: long, seconds: 758.9, latency: 6.61, engine: 'Claude (abonnement)', ia: 'appliquée', style: 'code' }),
    entry(now, 7, { app: 'Google Chrome', raw: 'bonjour julien je reviens vers toi pour le site', text: 'Bonjour Julien,\n\nJe reviens vers toi pour le site.\n\nBonne journée,\nCamille', seconds: 12, latency: 2.4, engine: 'Claude (abonnement)', ia: 'appliquée', style: 'email' }),
    entry(now, 12, { app: 'Code', raw: `il faut relancer le script sur ${unbreakable} et vérifier ${link}`, text: `Il faut relancer le script sur ${unbreakable} et vérifier ${link}`, seconds: 9.2, latency: 0.7, style: 'code' }),
    entry(now, 20, { app: 'Mail', raw: "tu peux m'envoyer le devis demain non pardon lundi", text: "tu peux m'envoyer le devis demain non pardon lundi", seconds: 5.1, latency: 3.9, engine: 'Claude (abonnement)', ia: 'écartée (texte raccourci de moitié, réponse au lieu d\'une correction)', style: 'email' }),
    entry(now, 31, { app: 'Code', raw: "on reprend demain la refonte de l'interface et je voulais aussi dire que", text: "On reprend demain la refonte de l'interface et je voulais aussi dire que", seconds: 47, latency: 0, engine: 'Annulée', style: 'code' }),
    entry(now, 44, { app: 'Notes', raw: 'traduis en anglais', text: 'Could you send me the quote by Monday?', seconds: 2.2, latency: 2.9, engine: 'Claude (abonnement)', command: true, style: 'neutral' }),
    entry(now, 60 * 26, { app: 'WhatsApp', raw: 'ça marche à demain 👍🎉', text: 'Ça marche, à demain 👍🎉', seconds: 2.4, latency: 0.5, style: 'chat' }),
    entry(now, 60 * 27, { app: 'Slack', raw: german.toLowerCase(), text: german, seconds: 6.3, latency: 0.6, style: 'chat' }),
    entry(now, 60 * 50, { app: '', raw: 'enregistrement repris', text: 'Enregistrement repris depuis le menu.', seconds: 310, latency: 0, engine: 'Retranscription' }),
    entry(now, 60 * 24 * 9, { app: 'Code', raw: 'une vieille dictée', text: "Une vieille dictée, d'il y a neuf jours.", seconds: 3, latency: 0.4, style: 'code' }),
  ];
  const filler = 'pour voir une longue liste défiler, avec des dictées de une à cinq lignes comme dans un vrai historique';
  for (let i = 0; i < rows; i++) {
    list.push(entry(now, 60 * 24 * 10 + i * 37, { app: i % 3 === 0 ? 'Google Chrome' : 'Code', raw: `dictée de remplissage ${i}`, text: `Dictée de remplissage numéro ${i}, ${Array.from({ length: 1 + (i % 5) }, () => filler).join(', ')}.`, seconds: 4 + (i % 9), latency: 0.4 + (i % 5) / 10, style: 'code' }));
  }
  return list;
}

function extremeSettings(): Settings {
  const s = baseSettings();
  s.vocabulary = ['Donaudampfschifffahrtsgesellschaftskapitän', 'X', 'myApp', 'Hôtel-Dieu de Saint-Jean-Pied-de-Port (annexe)', '🎉 Fête',
    ...Array.from({ length: 300 }, (_, i) => `Mot${i + 1}`)];
  s.fixes = [
    { id: id('F'), from: 'une expression entendue de travers particulièrement longue à lire', to: 'Expression', learned: true, source: 'retouche' },
    { id: id('F'), from: 'IQ', to: 'Haiku', learned: true, source: 'revue' },
    { id: id('F'), from: 'a', to: 'Donaudampfschifffahrtsgesellschaftskapitänsmützenabzeichen', learned: true, source: 'historique' },
    { id: id('F'), from: 'Post grès', to: 'Postgres' },
    ...Array.from({ length: 200 }, (_, i): WordFix => ({ id: id('F'), from: `faute${i + 1}`, to: `Correct${i + 1}`, learned: (i + 1) % 2 === 0, source: (i + 1) % 2 === 0 ? 'revue' : null })),
  ];
  s.snippets = [
    { id: id('S'), trigger: 'mon adresse', text: '12 rue des Lilas, 33000 Bordeaux' },
    { id: id('S'), trigger: 'une phrase déclencheur beaucoup trop longue pour tenir sur une seule ligne de la liste des raccourcis',
      text: Array.from({ length: 12 }, (_, i) => `Ligne ${i + 1} d'une signature de mail à rallonge, avec des mentions légales.`).join('\n') },
    { id: id('S'), trigger: 'x', text: 'y' },
    ...Array.from({ length: 40 }, (_, i): Snippet => ({ id: id('S'), trigger: `raccourci ${i + 1}`, text: `Texte du raccourci ${i + 1}` })),
  ];
  s.appRules = [...defaultAppRules(), { id: id('A'), bundleID: 'com.exemple.une-application.au-nom-de-paquet.interminable.helper.renderer', name: 'Une application au nom vraiment interminable pour une ligne de liste', style: 'neutral' }];
  s.hotkey = 'rightCommand';
  return s;
}

function extremeReview(now: Date): ReviewState {
  return {
    lastRun: ago(now, 60 * 5),
    lastSummary: '12 appris automatiquement, 7 à valider.',
    items: [
      ...Array.from({ length: 7 }, (_, i) => ({
        id: id('R'), kind: i % 2 === 0 ? 'correction' : 'mot', from: i % 2 === 0 ? `Entendu de travers ${i}` : null, to: `NomPropre${i}`,
        reason: i === 0 ? "Une raison très longue donnée par le modèle, qui explique sur plusieurs lignes pourquoi ce nom lui semble mal transcrit dans au moins trois dictées récentes, exemples à l'appui." : 'Marque citée deux fois.',
        example: `on teste Entendu de travers ${i} sur les fiches du catalogue`, confidence: i % 3 === 0 ? 'haute' : 'moyenne', status: 'proposée', date: ago(now, 60 * 5),
      })),
      ...Array.from({ length: 60 }, (_, i) => ({
        id: id('R'), kind: 'correction', from: `faute${i}`, to: `Correct${i}`, reason: `Vu ${i + 2} fois.`, example: null, confidence: 'haute', status: 'appliquée', date: ago(now, 60 * 24 * i),
      })),
    ],
  };
}

// ─── Assembly ───────────────────────────────────────────────────────────────────────────────────────────────

function lifetime(items: HistoryEntry[], extra: Partial<LifetimeStats> = {}): LifetimeStats {
  const counted = items.filter((e) => !e.command && e.engine !== 'Annulée' && e.engine !== 'Retranscription');
  const words = counted.reduce((n, e) => n + (e.text.trim() ? e.text.trim().split(/\s+/u).length : 0), 0);
  const seconds = counted.reduce((n, e) => n + e.seconds, 0);
  const since = counted.reduce<string | null>((min, e) => (min === null || e.date < min ? e.date : min), null);
  return { words, seconds, dictations: counted.length, since, ...extra };
}

export function todayOf(items: HistoryEntry[], now: Date): LifetimeStats {
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  return lifetime(items.filter((e) => new Date(e.date).getTime() >= start));
}

export function makeState(set: DataSet, opts: { now: Date; platform: 'macos' | 'windows'; glass: boolean; missing: boolean; rows?: number }): AppState {
  seq = 0;
  const { now } = opts;
  const sys = system(opts.platform, opts.glass);
  let settings: Settings;
  let history: HistoryEntry[];
  let review: ReviewState;
  let total: LifetimeStats;
  switch (set) {
    case 'extreme':
      settings = extremeSettings();
      history = extremeHistory(now, opts.rows ?? 400);
      review = extremeReview(now);
      total = lifetime(history);
      break;
    case 'vide':
      settings = baseSettings();
      history = [];
      review = { lastRun: null, lastSummary: null, items: [] };
      total = { words: 0, seconds: 0, dictations: 0, since: null };
      break;
    default:
      settings = courantSettings();
      history = courantHistory(now);
      review = courantReview(now);
      // The counters outlive the history: a few months of dictations.
      total = { words: 48_212, seconds: 21_840, dictations: 1_318, since: iso(new Date(now.getFullYear(), now.getMonth() - 3, 2, 9, 14)) };
  }
  if (opts.platform === 'windows') settings.hotkey = 'ctrlWin';
  const granted = !opts.missing;
  return {
    contract: 1,
    system: sys,
    status: {
      permissions: Object.fromEntries(sys.permissions.map((p) => [p, granted])),
      transcription: opts.missing ? { state: 'downloading', percent: 42 } : { state: 'ready' },
      hotkeyActive: granted,
      activity: 'idle',
    },
    settings,
    history,
    stats: { lifetime: total, today: todayOf(history, now) },
    review: { state: review, running: false },
  };
}
