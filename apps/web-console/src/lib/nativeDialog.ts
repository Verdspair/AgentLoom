import { isTauri } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

export function canPickNativeDirectory(): boolean {
  try {
    return typeof window !== "undefined" && isTauri();
  } catch {
    return false;
  }
}

export async function pickNativeDirectory(title: string): Promise<string | null> {
  if (!canPickNativeDirectory()) {
    return null;
  }
  const selected = await open({
    directory: true,
    multiple: false,
    title
  });
  return typeof selected === "string" ? selected : null;
}
