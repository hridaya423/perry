import type { PermissionSnapshot } from "../contract.ts";
import { system } from "./platform.ts";

export type Pane = "accessibility" | "screenRecording" | "microphone" | "inputMonitoring";

export type Permission = { pane: Pane; name: string; why: string; access: string; granted: boolean; unavailable: string | null };

const copy: Record<Pane, { name: string; why: string; access: string }> = {
  accessibility: {
    name: system === "linux" ? "Remote control" : "Control other apps",
    why: "Lets Perry click and type in other apps.",
    access: "So I can read and click in your apps. Your desktop asks once; choose Allow.",
  },
  screenRecording: {
    name: system === "linux" ? "Screen sharing" : "Screen capture",
    why: "Lets Perry see what’s in your windows so answers match your screen.",
    access: "So I can see what you see. Your desktop asks once; choose Share.",
  },
  microphone: {
    name: "Microphone",
    why: "Lets Perry hear you for talk and dictation.",
    access: "So I can hear you when you talk to me.",
  },
  inputMonitoring: {
    name: system === "linux" ? "Global shortcuts" : "Keyboard shortcuts",
    why: "Lets Perry notice the dictation key when another app is in front.",
    access: "So your shortcut works in every app. Your desktop asks once; choose Allow.",
  },
};

const usable = (state: string) => state === "granted";

export function permissions(snapshot: PermissionSnapshot | null, wayland = false): Permission[] {
  const granted: Record<Pane, boolean> = {
    accessibility: snapshot?.accessibility ?? false,
    screenRecording: usable(snapshot?.screen_recording ?? "not_determined"),
    microphone: usable(snapshot?.microphone ?? "not_determined"),
    inputMonitoring: snapshot?.input_monitoring ?? false,
  };
  const panes: Pane[] = system === "linux" ? ["screenRecording", "accessibility", "microphone", "inputMonitoring"] : ["microphone"];
  const unavailable: Record<Pane, string | null> = {
    accessibility: null,
    screenRecording: wayland ? "X11 apps only on Wayland" : null,
    microphone: system === "linux" && snapshot?.microphone === "denied" ? "No sound server is running" : null,
    inputMonitoring: wayland && !granted.inputMonitoring ? "Your desktop has no shortcut portal" : null,
  };
  return panes.map((pane) => ({ pane, ...copy[pane], granted: granted[pane] && !unavailable[pane], unavailable: unavailable[pane] }));
}
