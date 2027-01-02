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

/** A subscription of a plan of a situation. */
export type OwnSubscription = {
  id?: number;
  need_payment_information_update?: boolean;
  next_billing_date?: string | null;
  next_retry_date?: string | null;
  status?: "ACTIVE" | "CANCELED" | "PAST_DUE" | "TRIALING" | null;
  update_url?: string | null;
};

export type OwnPlanType = "onetime" | "subscription";

/** A plan of an account in a situation. */
export type OwnPlan = {
  code?: string;
  group_code?: string;
  period_days?: number | null;
  storage_space?: number | null;
  subscription?: OwnSubscription | null;
  type?: OwnPlanType | null;
};

export type OwnLastPayment = {
  method?: string;
  provider?: string;
};

export type OwnPaymentPlan = {
  name?: string;
  period_days?: number | null;
  price?: string | null;
  type?: OwnPlanType | null;
};

export type OwnRefund = {
  amount_actual: string;
};

/** One payment in the history of a situation. */
export type OwnPayment = {
  id?: number;
  amount: string;
  amount_actual?: string | null;
  amount_currency?: string;
  actual_currency_code?: string | null;
  coupon_code?: string | null;
  date?: string | null;
  invoice?: string | null;
  plan?: OwnPaymentPlan | null;
  refunded?: boolean;
  refunds?: ReadonlyArray<OwnRefund> | null;
  return_status?: string;
  type?: string;
};

/** A member of a family in a situation. */
export type OwnFamilyMember = {
  id?: number;
  name: string;
  is_owner?: boolean;
  created_at?: string | null;
  disk_used?: number | null;
};

/** An invitation of a family in a situation. */
export type OwnFamilyInvite = {
  code: string;
  created_at?: string | null;
  user_id?: number | null;
};

/** A family that an account owns or joins in a situation. */
export type OwnFamily = {
  owner?: string | null;
  plan?: string | null;
  members?: ReadonlyArray<OwnFamilyMember> | null;
  invites?: ReadonlyArray<OwnFamilyInvite> | null;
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
    is_eligible_for_friend_invitation?: boolean;
    days_until_files_are_deleted?: number | null;
    plan?: OwnPlan | null;
    expiration_date?: string | null;
    extend_30?: string | null;
    extend_365?: string | null;
    has_pending_payment?: boolean;
    last_payment?: OwnLastPayment | null;
    pending_bitpay?: string | null;
    can_create_sub_account?: boolean;
    is_sub_account?: boolean;
    family_owner?: string | null;
  };
  /** They replace the sample files. */
  files?: ReadonlyArray<OwnFile>;
  feeds?: ReadonlyArray<OwnFeed>;
  /** They replace the sample friends and requests. */
  friends?: ReadonlyArray<SituationFriend>;
  payments?: ReadonlyArray<OwnPayment> | null;
  family?: OwnFamily | null;
  /** These videos show in lists, but do not play. */
  lost_files?: ReadonlyArray<number>;
  /** Offer two HLS audio tracks with different test tones. */
  multi_audio?: boolean;
  faults?: ReadonlyArray<Fault>;
};
