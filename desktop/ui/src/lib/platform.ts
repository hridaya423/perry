export type System = "windows" | "linux";

export const system: System = navigator.userAgent.includes("Windows") ? "windows" : "linux";

export const reducedMotion = (): boolean => matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Whether the text names a folder from the root of a drive, share or file system. */
export const isAbsoluteFolder = (path: string, on: System = system): boolean =>
  on === "windows" ? /^(?:[A-Za-z]:[\\/]|\\\\[^\\])/.test(path) : path.startsWith("/");
