import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  ImageRecognitionInput,
  SearchResult,
  Snapshot,
  TextEmbeddingInput,
} from "./types";

export const api = {
  snapshot: () => invoke<Snapshot>("get_snapshot"),
  addRoot: (path: string) => invoke<Snapshot>("add_root", { path }),
  removeRoot: (path: string) => invoke<Snapshot>("remove_root", { path }),
  startIndex: () => invoke<void>("start_index"),
  updateImageSettings: (settings: ImageRecognitionInput) =>
    invoke<Snapshot>("update_image_settings", { settings }),
  updateTextEmbeddingSettings: (settings: TextEmbeddingInput) =>
    invoke<Snapshot>("update_text_embedding_settings", { settings }),
  search: (query: string, limit = 30) =>
    invoke<SearchResult[]>("search", { query, limit }),
  openFile: (path: string) => invoke<void>("open_file", { path }),
  revealFile: (path: string) => invoke<void>("reveal_file", { path }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
};

export async function pickFolders(): Promise<string[]> {
  const selected = await open({
    directory: true,
    multiple: true,
    title: "选择要索引的文件夹",
  });
  if (!selected) {
    return [];
  }
  return Array.isArray(selected) ? selected : [selected];
}

export function errorText(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}
