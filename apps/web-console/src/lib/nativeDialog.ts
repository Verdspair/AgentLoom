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
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title
    });
    if (typeof selected === "string" && selected.trim().length > 0) {
      return selected;
    }
    if (Array.isArray(selected) && typeof selected[0] === "string" && selected[0].trim().length > 0) {
      return selected[0];
    }
    return null;
  } catch {
    return null;
  }
}
