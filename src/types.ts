export interface RootRecord {
  path: string;
  addedAt: number;
}

export interface DbStats {
  totalFiles: number;
  indexedFiles: number;
  errorFiles: number;
  emptyFiles: number;
  totalChunks: number;
  lastIndexedAt: number | null;
  roots: RootRecord[];
}

export interface Snapshot extends DbStats {
  isIndexing: boolean;
  supportedExtensions: string[];
  watch: WatchStatus;
  imageRecognition: ImageRecognitionSettings;
  textEmbedding: TextEmbeddingSettings;
}

export type ImageRecognitionMode = "off" | "local" | "cloud";

export interface ImageRecognitionSettings {
  mode: ImageRecognitionMode;
  cloudEndpoint: string;
  cloudModel: string;
  cloudApiKeySet: boolean;
}

export interface ImageRecognitionInput {
  mode: ImageRecognitionMode;
  cloudEndpoint: string;
  cloudModel: string;
  cloudApiKey?: string | null;
}

export type TextEmbeddingMode = "local" | "cloud";

export interface TextEmbeddingSettings {
  mode: TextEmbeddingMode;
  cloudEndpoint: string;
  cloudModel: string;
  cloudApiKeySet: boolean;
}

export interface TextEmbeddingInput {
  mode: TextEmbeddingMode;
  cloudEndpoint: string;
  cloudModel: string;
  cloudApiKey?: string | null;
}

export interface WatchStatus {
  state: string;
  pendingFiles: number;
  updatedFiles: number;
  removedFiles: number;
  watchedRoots: number;
  message: string | null;
}

export interface IndexProgress {
  phase: string;
  totalFiles: number;
  processedFiles: number;
  indexedFiles: number;
  skippedFiles: number;
  failedFiles: number;
  emptyFiles: number;
  currentFile: string | null;
}

export interface IndexSummary {
  scannedFiles: number;
  indexedFiles: number;
  skippedFiles: number;
  failedFiles: number;
  emptyFiles: number;
  removedFiles: number;
  totalChunks: number;
}

export interface SearchResult {
  fileId: number;
  path: string;
  name: string;
  ext: string;
  size: number;
  modified: number;
  snippet: string;
  score: number;
  matches: number;
  page: number | null;
}
