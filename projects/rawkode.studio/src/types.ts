export type LayerType = "audio" | "background" | "camera" | "html" | "remotion" | "screen" | "video";
export type PeopleRole = "guests" | "hosts" | "producer";
export type SourceType = "audio" | "camera" | "comment" | "graphic" | "html" | "remotion" | "screen" | "video" | "browser";
export type StudioPhase = "designing" | "previewing" | "live" | "recording";
export type SceneLayout =
  | "dynamic-grid"
  | "freeform"
  | "remotion"
  | "screen-only"
  | "screenshare"
  | "side-by-side"
  | "solo"
  | "spotlight";
export type StudioMode = "stage" | "director";
export type StudioBrandTheme = "dark" | "rawkode" | "minimal";

export interface StudioBanner {
  id: string;
  text: string;
  subtext?: string;
  ticker?: boolean;
}

export interface StudioBrandConfig {
  accentColor: string;
  showLogo: boolean;
  showNameTags: boolean;
  theme: StudioBrandTheme;
}

export interface StudioChatMessage {
  createdAt: number;
  id: string;
  senderName: string;
  senderRole: string;
  text: string;
}

export interface StudioRoomPresenceMember {
  clientId: string;
  githubHandle: string | null;
  name: string;
  role: string;
}

export interface StudioBroadcastSummary {
  broadcastId: string | null;
  dashPlaybackUrl: string | null;
  destinations: Array<{
    destinationId: string;
    lastError: string | null;
    name: string;
    platform: "youtube" | "twitch" | "linkedin" | "x" | "custom";
    status: "idle" | "starting" | "live" | "error" | "stopped";
  }>;
  errorMessage: string | null;
  hlsPlaybackUrl: string | null;
  llhlsPlaybackUrl: string | null;
  startedAt: number | null;
  state: "idle" | "starting" | "connecting" | "live" | "stopping" | "ended" | "failed";
}
export type TransitionAxis = "x" | "y";
export type TransitionDirection = "down" | "left" | "right" | "up";
export type SceneTransition =
  | "blur"
  | "cube-spin"
  | "cut"
  | "fade"
  | "flip"
  | "glitch"
  | "pop"
  | "scale"
  | "slide"
  | "typewriter"
  | "wipe";

export type SceneAction =
  | { type: "changeScene"; sceneId: string }
  | { type: "runHook"; hookId: string };

export type SceneSwitchEffect = {
  kind: "motion-transition";
  transition: SceneTransition;
  axis?: TransitionAxis;
  direction?: TransitionDirection;
  durationSeconds?: number;
};

export type OverlayRole = "banner" | "comment" | "lower-third" | "ticker";

export interface OverlayTransitionEffect {
  kind: "motion-transition";
  transition: SceneTransition;
  axis?: TransitionAxis;
  direction?: TransitionDirection;
  durationSeconds?: number;
}

export type RemotionCompositionId = "rawkode-intro" | "rawkode-outro";

export interface OverlayLifecycle {
  enter?: OverlayTransitionEffect;
  exit?: OverlayTransitionEffect;
  visibleSeconds?: number;
}

export interface LayerSettings {
  media?: {
    onEnd?: SceneAction[];
  };
  overlay?: {
    role: OverlayRole;
    lifecycle: OverlayLifecycle;
  };
  remotion?: {
    compositionId: RemotionCompositionId;
    title: string;
    subtitle?: string;
  };
  [key: string]: unknown;
}

export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface StudioSource {
  id: string;
  name: string;
  type: SourceType;
  status: "ready" | "muted" | "missing" | "loading";
  color?: string;
  label?: string;
  roles?: PeopleRole[];
  settings?: Record<string, unknown>;
}

export interface StudioLayer {
  id: string;
  name: string;
  type: LayerType;
  sourceId?: string;
  enabled: boolean;
  locked?: boolean;
  opacity: number;
  bounds: Bounds;
  color?: string;
  label?: string;
  html?: string;
  settings?: LayerSettings;
}

export interface ScenePreset {
  id: string;
  isCustom?: boolean;
  name: string;
  layerIds: string[];
  layout?: SceneLayout;
  stinger?: SceneSwitchEffect;
  transition?: SceneTransition;
}

export type StudioScene = ScenePreset;

export interface CanvasResolution {
  width: number;
  height: number;
  fps: number;
}

export interface LowerThirdDraft {
  speaker: string;
  comment: string;
}

export interface StudioAudioMixControl {
  gain: number;
  muted: boolean;
}

export interface ActiveSceneStinger {
  effect: SceneSwitchEffect;
  fromSceneId: string;
  generation?: number;
  toSceneId: string;
}

export interface ActiveOverlay {
  generation?: number;
  layerId: string;
  lifecycle: OverlayLifecycle;
  phase: "entering" | "visible" | "exiting";
}

export interface StudioState {
  resolution: CanvasResolution;
  activeScreenShareSourceId: string;
  audioMix: Record<string, StudioAudioMixControl>;
  onStageSourceIds: string[];
  phase: StudioPhase;
  sources: StudioSource[];
  scenes: StudioScene[];
  layers: StudioLayer[];
  previewSceneId: string;
  programSceneId: string;
  selectedLayerId: string;
  htmlDraft: string;
  lowerThird: LowerThirdDraft;
  activeOverlays: Record<string, ActiveOverlay>;
  activeStinger?: ActiveSceneStinger;
  lifecycleGeneration?: number;
  lastHookId?: string;
  banners?: StudioBanner[];
  activeBannerId?: string | null;
  brand?: StudioBrandConfig;
  isPlaying: boolean;
  isRecording: boolean;
  status: string;
}
