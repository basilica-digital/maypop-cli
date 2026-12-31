import {
  call as callFeed,
  type Operation as FeedOperation,
} from "maypop:baas/feed@0.1.0";
import { call, type Operation } from "maypop:baas/host@0.1.0";

type Args = Record<string, unknown>;

export type Caller = {
  appId: string;
  userId: string | null;
  roles: string[];
  isOwner: boolean;
  isAdmin: boolean;
  scopes: string;
  source: string;
};

export type Member = {
  id: string;
  username: string;
  role: string;
  avatarUrl?: string | null;
  connected?: boolean;
};

export type AcceptDecision<T = unknown> = {
  decision: "accept";
  data: T;
};

export type Rejection = {
  reason: string;
  code?: string;
  details?: unknown;
};

export type RejectDecision = {
  decision: "reject";
  rejection: Rejection;
};

export type Decision<T = unknown> = AcceptDecision<T> | RejectDecision;

export type KvEntry<T = unknown> = {
  key: string;
  value: T;
};

export type KvPage<T = unknown> = {
  entries: KvEntry<T>[];
  nextCursor: string | null;
  hasMore: boolean;
};

export type KvQueryOptions = {
  after?: string | null;
  limit?: number;
};

export type DriveFile = {
  id: string;
  cid: string;
  name: string;
  mimeType: string | null;
  size: number | null;
  uploadedBy: string;
  createdAt: string;
};

export type DriveReadResult = {
  file: DriveFile;
  base64: string;
};

export type DriveUrlResult = {
  file: DriveFile;
  url: string;
};

export type DriveDeleteTarget = string | { name: string } | { cid: string };

export type DriveListOptions = {
  after?: string | null;
  limit?: number;
};

export type DrivePage = {
  files: DriveFile[];
  nextCursor: string | null;
  hasMore: boolean;
};

export type NotifyTarget =
  | { recipients: string[]; topic?: never; all?: never }
  | { topic: string; recipients?: never; all?: never }
  | { all: true; recipients?: never; topic?: never };

export type NotifySendRequest = NotifyTarget & {
  title: string;
  body?: string;
  path?: string;
  data?: Record<string, unknown>;
};

export type NotifySendResult = {
  accepted: true;
};

export type NotifySubscriptionRequest = {
  topic: string;
  userId?: string;
};

export type NotifySubscribeResult = {
  subscribed: true;
  topic: string;
};

export type NotifyUnsubscribeResult = {
  subscribed: false;
  topic: string;
};

/** A button on a feed card. Pressing it runs one of your functions as the person who pressed. */
export type FeedButton = {
  /** Names the choice: 1-32 letters, digits and `_-`, unique on the card. */
  id: string;
  /** Required; at most 40 characters after trimming. */
  label: string;
  /** One of your app's live functions, with `signed_in` or `any` access and no roles. */
  run: string;
  /** What the function receives; at most 2 KiB of JSON. Leave it out to send `{}`. */
  input?: Record<string, unknown>;
  /** What the function receives instead when someone presses the choice they already made, to take it back. Same rules as `input`; needs a `tally`. */
  undo?: Record<string, unknown>;
  /**
   * Where your function keeps one KV record per person: `<tally>/<userId>`, holding the chosen button's `id`.
   * Home counts those records, up to 5,000. Buttons with the same `tally` are one choice; a card has at most 2 tallies.
   */
  tally?: string;
};

/** A labelled value, such as "Points" and `412`. */
export type FeedStat = {
  /** Required; at most 40 characters after trimming, on one line. */
  label: string;
  /**
   * A number from -1e15 to 1e15, which Home writes the way the reader's language does, with at most 3 decimals.
   * Or a text of at most 16 characters, such as `"3:42"`, which Home shows as you sent it.
   */
  value: number | string;
};

/** A piece of a feed card, chosen by its `type`. `stats` shows 1-4 values in large type. */
export type FeedBlock = { type: "stats"; items: FeedStat[] };

/** A card on Home. Posting is refused when a field breaks its limit or the card has any other field. */
export type FeedCard = {
  /** Names the card: 1-128 letters, digits and `_-/.:`. Each key holds one live card; posting it again replaces that card. */
  key: string;
  /** Required; at most 120 characters after trimming. */
  title: string;
  /** At most 1,000 characters after trimming; blank leaves it out. */
  body?: string;
  /** Where tapping the card opens your app: a path that starts with a single `/`. */
  path?: string;
  /** Drawn in order between the body and the buttons; at most 6. */
  blocks?: FeedBlock[];
  /** At most 6. */
  buttons?: FeedButton[];
};

export type FeedPostResult = {
  id: string;
  /** `true` when the key already had a live card, which this post replaced in place. */
  replaced: boolean;
};

export type FeedRemoveResult = {
  /** `false` when the key had no live card. */
  removed: boolean;
};

export type FunctionProduct = {
  id: string;
  sku: string;
  name: string;
  kind: "one_time" | "monthly";
  amount: number;
  currency: string;
  display: string;
};

export type FunctionProductList =
  | { status: "available"; products: FunctionProduct[] }
  | { status: "unavailable"; reason: string };

export type FunctionOwnership =
  | { skus: string[] }
  | { status: "unavailable"; reason: string };

function request<T = unknown>(op: Operation, args: unknown = {}): T {
  return JSON.parse(call(op, JSON.stringify(args))) as T;
}

function feedRequest<T>(op: FeedOperation, args: unknown): T {
  return JSON.parse(callFeed(op, JSON.stringify(args))) as T;
}

export function accept<T = null>(data?: T): AcceptDecision<T> {
  return {
    decision: "accept",
    data: (data === undefined ? null : data) as T,
  };
}

export function reject(
  reason: string,
  extra?: { code?: string; details?: unknown },
): RejectDecision {
  return {
    decision: "reject",
    rejection: { ...extra, reason },
  };
}

export function caller(): Caller {
  return request<Caller>("caller");
}

export function members(): Member[] {
  return request<Member[]>("members");
}

export const access = {
  listUsers: members,
};

export const roles = {
  has: (role: string): boolean => caller().roles.includes(role),
  listMembers: members,
};

function query<T = unknown>(prefix: string, limit?: number): KvEntry<T>[];
function query<T = unknown>(prefix: string, options: KvQueryOptions): KvPage<T>;
function query<T = unknown>(
  prefix: string,
  options: number | KvQueryOptions = 50,
): KvEntry<T>[] | KvPage<T> {
  const { limit = 50, after } =
    typeof options === "number" ? { limit: options, after: undefined } : options;
  const args: Record<string, unknown> = { prefix, limit };
  if (after != null) args.after = after;
  const page = request<KvPage<T>>("kv-query", args);
  return typeof options === "number" ? page.entries : page;
}

export const kv = {
  get: <T = unknown>(key: string): T | null =>
    request<T | null>("kv-get", { key }),
  set: (key: string, value: unknown): null =>
    request<null>("kv-set", { key, value }),
  delete: (key: string): null => request<null>("kv-delete", { key }),
  query,
  count: (prefix: string): number => request<number>("kv-count", { prefix }),
};

function listDrive(prefix?: string): DriveFile[];
function listDrive(
  prefix: string | undefined,
  options: DriveListOptions,
): DrivePage;
function listDrive(
  prefix?: string,
  options?: DriveListOptions,
): DriveFile[] | DrivePage {
  if (options === undefined) {
    return request<DriveFile[]>(
      "drive-list",
      prefix === undefined ? {} : { prefix },
    );
  }
  const args: Record<string, unknown> = { limit: options.limit ?? 50 };
  if (prefix !== undefined) args.prefix = prefix;
  if (options.after != null) args.after = options.after;
  return request<DrivePage>("drive-list", args);
}

export const drive = {
  write: (
    name: string,
    base64: string,
    mimeType = "application/octet-stream",
  ): DriveFile =>
    request<DriveFile>("drive-write", { name, base64, mimeType }),
  read: (name: string): DriveReadResult =>
    request<DriveReadResult>("drive-read", { name }),
  url: (name: string): DriveUrlResult =>
    request<DriveUrlResult>("drive-url", { name }),
  metadata: (name: string): DriveFile =>
    request<DriveFile>("drive-metadata", { name }),
  list: listDrive,
  delete: (target: DriveDeleteTarget): null =>
    request<null>(
      "drive-delete",
      typeof target === "string" ? { name: target } : target,
    ),
};

export const ai = {
  models: (): unknown => request("ai-models"),
  chat: (args: Args): unknown => request("ai-chat", { ...args, stream: false }),
  decide: (args: Args): unknown => request("ai-decide", args),
  image: (
    args: Args & { prompt: string },
  ): { data: { b64_json?: string; url?: string }[] } =>
    request<{ data: { b64_json?: string; url?: string }[] }>("ai-image", args),
  video: (args: Args): unknown => request("ai-video", args),
  audio: (args: Args): unknown => request("ai-audio", args),
  transcribe: (args: Args): unknown => request("ai-transcribe", args),
};

export const purchases = {
  products: (): FunctionProductList =>
    request<FunctionProductList>("products"),
  owned: (): FunctionOwnership => request<FunctionOwnership>("owned"),
};

export const notify = {
  send: (args: NotifySendRequest): NotifySendResult =>
    request<NotifySendResult>("notify", args),
  subscribers: (topic: string): string[] =>
    request<string[]>("subscribers", { topic }),
  subscribe: (args: NotifySubscriptionRequest): NotifySubscribeResult =>
    request<NotifySubscribeResult>("notify-subscribe", args),
  unsubscribe: (args: NotifySubscriptionRequest): NotifyUnsubscribeResult =>
    request<NotifyUnsubscribeResult>("notify-unsubscribe", args),
};

/**
 * Cards on Home; needs `feed = true` on the function. `post` adds a card or
 * replaces the live card with the same key. `remove` takes the key's live card
 * off Home, and posting that key again makes a new card.
 */
export const feed = {
  post: (card: FeedCard): FeedPostResult =>
    feedRequest<FeedPostResult>("post", card),
  remove: (key: string): FeedRemoveResult =>
    feedRequest<FeedRemoveResult>("remove", { key }),
};

export function emit(topic: string, data?: unknown): null {
  return request<null>("emit", { topic, data: data ?? null });
}

export function log(message: string, fields?: Args): null {
  return request<null>(
    "log",
    fields === undefined ? { message } : { message, fields },
  );
}
