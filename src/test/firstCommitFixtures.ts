// Builders of the first commit's wire types for the dialog's and the tree's tests: the story of the
// approved prototype (a plain folder with 128 files, the identity Sam Rivera) and its flagged variant.

import type { ApiError } from "../bindings/ApiError";
import type { FirstCommitEntries } from "../bindings/FirstCommitEntries";
import type { FirstCommitEntry } from "../bindings/FirstCommitEntry";
import type { FirstCommitFailure } from "../bindings/FirstCommitFailure";
import type { FirstCommitPreview } from "../bindings/FirstCommitPreview";
import type { FlaggedEntry } from "../bindings/FlaggedEntry";
import { ApiCallError } from "../lib/transport";

export const FOLDER = "/home/user/projects/invoices";

/** 2024-05-01 14:03 UTC, the "As of" time of the prototype. */
export const AS_OF = 1_714_572_180_000;

export function folderEntry(path: string, files: number, bytes: number): FirstCommitEntry {
  return { path, name: path.slice(path.lastIndexOf("/") + 1), kind: "folder", files, bytes };
}

export function fileEntry(path: string, bytes: number, kind: FirstCommitEntry["kind"] = "file"): FirstCommitEntry {
  return { path, name: path.slice(path.lastIndexOf("/") + 1), kind, files: 1, bytes };
}

/** The top level of the prototype's plain folder: 128 files, 4.2 MB. */
export const TOP: readonly FirstCommitEntry[] = [
  folderEntry("assets", 9, 397_312),
  folderEntry("src", 96, 3_250_585),
  folderEntry("templates", 14, 626_688),
  fileEntry(".editorconfig", 214),
  fileEntry(".prettierrc", 96),
  fileEntry("LICENSE", 1126),
];

/** What `get_first_commit_entries` answers for `src`. */
export const SRC_ENTRIES: FirstCommitEntries = {
  dir: "src",
  entries: [
    folderEntry("src/components", 41, 1_258_291),
    folderEntry("src/lib", 22, 655_360),
    fileEntry("src/index.ts", 1434),
    fileEntry("src/types.ts", 3277),
  ],
};

export function firstCommitPreview(overrides: Partial<FirstCommitPreview> = {}): FirstCommitPreview {
  return {
    token: "preview-1",
    folder: FOLDER,
    as_of: AS_OF,
    action: "init_and_commit",
    branch: "main",
    message: "Initial commit",
    identity: { name: "Sam Rivera", email: "sam@example.com" },
    files: 128,
    bytes: 4_404_019,
    staged: 0,
    top_gitignore: false,
    folder_empty: false,
    nested_repositories: ["vendor/pdf-kit"],
    top: [...TOP],
    flagged: [],
    flagged_omitted: 0,
    ...overrides,
  };
}

/** Nothing to commit: an empty folder (`folder_empty`), or one whose every file is ignored. */
export function emptyPreview(folderEmpty: boolean, overrides: Partial<FirstCommitPreview> = {}): FirstCommitPreview {
  return firstCommitPreview({ folder_empty: folderEmpty, files: 0, bytes: 0, top: [], nested_repositories: [], ...overrides });
}

/** The flagged lines of the prototype: a secret, build output, a 72 MiB file and a 1.3 GB commit. */
export const FLAGGED: readonly FlaggedEntry[] = [
  { kind: "secret", path: ".env", files: 1, bytes: 1126 },
  { kind: "build_output", path: "node_modules", files: 2411, bytes: 1_288_490_189 },
  { kind: "large_file", path: "backup/invoices-2023.dump", files: 1, bytes: 75_497_472 },
  { kind: "large_commit", path: null, files: 2541, bytes: 1_395_864_371 },
];

/** The preview with "Check these first": the tick is required. */
export function flaggedPreview(overrides: Partial<FirstCommitPreview> = {}): FirstCommitPreview {
  return firstCommitPreview({
    files: 2541,
    bytes: 1_395_864_371,
    top: [
      folderEntry("assets", 9, 397_312),
      folderEntry("backup", 1, 75_497_472),
      folderEntry("node_modules", 2411, 1_288_490_189),
      folderEntry("src", 96, 3_250_585),
      fileEntry(".env", 1126),
      fileEntry("LICENSE", 1126),
    ],
    flagged: [...FLAGGED],
    ...overrides,
  });
}

export function failure(overrides: Partial<FirstCommitFailure> = {}): FirstCommitFailure {
  return {
    stage: "commit",
    message: "git commit failed",
    output: "pre-commit husky - pre-commit script failed (code 1)\n1 problem (1 error, 0 warnings)",
    initialized: true,
    ...overrides,
  };
}

/** An `ApiCallError` of the code, with details when given. */
export function apiError(code: ApiError["code"], details: ApiError["details"] = null, message = code): ApiCallError {
  return new ApiCallError({ code, message, fields: [], details });
}
