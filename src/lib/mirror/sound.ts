/** Sound cues through plain `HTMLAudioElement`s: one element per cue, rewound on every play. */
import { SOUND_CUES, type SoundCue } from "./script";

export interface AudioLike {
  currentTime: number;
  volume: number;
  preload: string;
  play(): Promise<void> | void;
  pause(): void;
}

export const soundUrl = (cue: SoundCue) => `/sounds/${cue}.wav`;

export function createSoundPlayer(enabled: () => boolean, make: (url: string) => AudioLike = (u) => new Audio(u)) {
  const cache = new Map<SoundCue, AudioLike>();
  const element = (cue: SoundCue) => {
    let a = cache.get(cue);
    if (!a) {
      a = make(soundUrl(cue));
      a.preload = "auto";
      cache.set(cue, a);
    }
    return a;
  };
  return {
    /** Creates every element up front so the first cue has no loading delay. */
    preload() {
      for (const cue of SOUND_CUES) element(cue);
    },
    play(cue: SoundCue) {
      if (!enabled()) return;
      try {
        const a = element(cue);
        a.currentTime = 0;
        // Autoplay policies or a missing file must never break the guest flow.
        void Promise.resolve(a.play()).catch(() => undefined);
      } catch {
        /* sound is decoration */
      }
    },
    stopAll() {
      cache.forEach((a) => a.pause());
    },
  };
}
