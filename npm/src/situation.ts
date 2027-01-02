/** A file of a situation. One with `files` is a folder. */
export type OwnFile = {
  id: number;
  name: string;
  files?: ReadonlyArray<OwnFile>;
  created_at?: string;
  updated_at?: string;
  sort_by?: string;
  start_from?: number;
  shared_by?: string;
  text?: string;
  language?: { code: string; name: string; default?: boolean };
};

/** An RSS feed of a situation. `folder` and `file` are IDs of its files. */
export type OwnFeed = {
  title: string;
  url: string;
  id?: number;
  folder?: number;
  keyword?: string;
  unwanted_keywords?: string;
  paused?: boolean;
  error?: string;
  items?: ReadonlyArray<{ title: string; id?: number; failed?: string; file?: number }>;
};

/** What goes wrong. Bytes count from the start of the reply. */
export type Effect =
  | "hold"
  | "hold_reply"
  | "lose_reply"
  | "file_not_reachable"
  | { status: number }
  | { delay_ms: number }
  | { bytes_per_second: number }
  | { cut_after: number }
  | { stall_after: number }
  | { change_byte: number }
  | { stop_upload_after: number };

export type Fault = {
  /** A name from `putilator operations`. */
  operation: string;
  effect: Effect;
  /** Send Retry-After with a status fault, in whole seconds (0 or more). */
  retry_after_seconds?: number;
  /** Acts only on this file, or on the list of this folder. */
  file?: number;
  /** Acts only on this segment of a stream. The first one is 1. */
  segment?: number;
  /** How many requests it acts on. Without it, all of them. */
  times?: number;
};

export type SituationName = "expired-account" | "lost-file" | "multi-audio" | "one-503";

export type SituationFriend = {
  name: string;
  /** Defaults to "friend". */
  state?: "friend" | "waiting" | "asked";
};

export type Situation = {
  account?: {
    status?: "active" | "inactive" | "stranger";
    days_until_files_are_deleted?: number;
    is_eligible_for_friend_invitation?: boolean;
  };
  /** They replace the sample files. */
  files?: ReadonlyArray<OwnFile>;
  feeds?: ReadonlyArray<OwnFeed>;
  /** They replace the sample friends and requests. */
  friends?: ReadonlyArray<SituationFriend>;
  /** These videos show in lists, but do not play. */
  lost_files?: ReadonlyArray<number>;
  /** Offer two HLS audio tracks with different test tones. */
  multi_audio?: boolean;
  faults?: ReadonlyArray<Fault>;
};
