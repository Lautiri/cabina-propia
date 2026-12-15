import { describe, expect, it, vi } from "vitest";
import { createSoundPlayer, soundUrl, type AudioLike } from "./sound";
import { SOUND_CUES } from "./script";

function fakeAudio(url: string): AudioLike & { url: string; plays: number } {
  return {
    url,
    plays: 0,
    currentTime: 5,
    volume: 1,
    preload: "",
    play() {
      this.plays++;
      return Promise.resolve();
    },
    pause: vi.fn(),
  };
}

describe("sound player", () => {
  it("plays a cue from its own file, rewinding it first", () => {
    const made: ReturnType<typeof fakeAudio>[] = [];
    const p = createSoundPlayer(() => true, (u) => {
      const a = fakeAudio(u);
      made.push(a);
      return a;
    });
    p.play("shutter");
    p.play("shutter");
    expect(made).toHaveLength(1);
    expect(made[0].url).toBe("/sounds/shutter.wav");
    expect(made[0].plays).toBe(2);
    expect(made[0].currentTime).toBe(0);
  });

  it("does nothing when sounds are off, and reads the flag at play time", () => {
    let on = false;
    const make = vi.fn(fakeAudio);
    const p = createSoundPlayer(() => on, make);
    p.play("chime");
    expect(make).not.toHaveBeenCalled();
    on = true;
    p.play("chime");
    expect(make).toHaveBeenCalledOnce();
  });

  it("never throws when the browser refuses to play", async () => {
    const bad: AudioLike = { currentTime: 0, volume: 1, preload: "", play: () => Promise.reject(new Error("blocked")), pause() {} };
    const p = createSoundPlayer(() => true, () => bad);
    expect(() => p.play("tick")).not.toThrow();
    const throwing = createSoundPlayer(() => true, () => {
      throw new Error("no audio");
    });
    expect(() => throwing.play("tick")).not.toThrow();
  });

  it("preloads every cue and can stop them all", () => {
    const made: AudioLike[] = [];
    const p = createSoundPlayer(() => true, (u) => {
      const a = fakeAudio(u);
      made.push(a);
      return a;
    });
    p.preload();
    expect(made).toHaveLength(SOUND_CUES.length);
    p.stopAll();
    made.forEach((a) => expect(a.pause).toHaveBeenCalled());
  });

  it("has a file name per cue", () => {
    expect(SOUND_CUES.map(soundUrl)).toEqual(SOUND_CUES.map((c) => `/sounds/${c}.wav`));
  });
});
