import { Effect, Schema } from "effect";

import { PutilatorError } from "./error.ts";
import type { Effect as FaultEffectInput } from "./situation.ts";

const Started = Schema.Struct({
  secret: Schema.String,
  token: Schema.String,
  url: Schema.String,
  video: Schema.NullOr(Schema.String),
});

export type Started = typeof Started.Type;

const Values = Schema.Record(Schema.String, Schema.String);

const Refused = Schema.Struct({ error: Schema.String });

export const Done = Schema.Struct({ done: Schema.Literal(true) });

export const Released = Schema.Struct({ released: Schema.Number });

/** How a fault list and a log entry name an effect. */
const FaultEffect = Schema.Union([
  Schema.Literals(["hold", "hold_reply", "lose_reply", "file_not_reachable"]),
  Schema.Struct({ status: Schema.Number }),
  Schema.Struct({ delay_ms: Schema.Number }),
  Schema.Struct({ bytes_per_second: Schema.Number }),
  Schema.Struct({ cut_after: Schema.Number }),
  Schema.Struct({ stall_after: Schema.Number }),
  Schema.Struct({ change_byte: Schema.Number }),
  Schema.Struct({ stop_upload_after: Schema.Number }),
]) satisfies Schema.Schema<FaultEffectInput>;

export const Faults = Schema.Struct({
  faults: Schema.Array(
    Schema.Struct({
      acted: Schema.Number,
      effect: FaultEffect,
      file: Schema.NullOr(Schema.Number),
      operation: Schema.String,
      retry_after_seconds: Schema.optionalKey(Schema.Number),
      segment: Schema.NullOr(Schema.Number),
      times: Schema.NullOr(Schema.Number),
      waiting: Schema.Number,
    }),
  ),
});

export const Log = Schema.Struct({
  dropped: Schema.Number,
  requests: Schema.Array(
    Schema.Struct({
      fault: Schema.NullOr(FaultEffect),
      file: Schema.NullOr(Schema.Number),
      method: Schema.String,
      number: Schema.Number,
      operation: Schema.NullOr(Schema.String),
      path: Schema.String,
      segment: Schema.NullOr(Schema.Number),
      status: Schema.NullOr(Schema.Number),
      unknown: Schema.Boolean,
      unknown_options: Schema.Array(Schema.String),
    }),
  ),
});

export const Records = Schema.Struct({
  dropped: Schema.Number,
  requests: Schema.Array(
    Schema.Struct({
      authorization: Schema.NullOr(Schema.String),
      body_missing: Schema.NullOr(Schema.String),
      form: Values,
      json: Schema.Unknown,
      method: Schema.String,
      path: Schema.String,
      query: Values,
    }),
  ),
});

type Reply<A> = Schema.Codec<A, unknown>;

const read = <A>(schema: Reply<A>, text: string) =>
  Schema.decodeUnknownEffect(Schema.fromJsonString(schema))(text).pipe(
    Effect.mapError(
      (cause) => new PutilatorError(`putilator gave a strange answer: ${text.slice(0, 200)}`, { cause }),
    ),
  );

export const readStarted = (line: string) => read(Started, line);

export const call = Effect.fnUntraced(function* <A>(
  { secret, url }: Started,
  schema: Reply<A>,
  name: string,
  body?: object,
) {
  const [isDone, text] = yield* Effect.tryPromise({
    try: async (signal) => {
      const response = await fetch(`${url}/_putilator/${name}`, {
        headers: { authorization: `Bearer ${secret}` },
        method: body ? "POST" : "GET",
        signal,
        ...(body && { body: JSON.stringify(body) }),
      });

      return [response.ok, await response.text()] as const;
    },
    catch: (cause) => new PutilatorError(`putilator does not answer at ${url}`, { cause }),
  });

  if (!isDone) {
    const { error } = yield* read(Refused, text);

    return yield* Effect.fail(new PutilatorError(`putilator refused ${name}: ${error}`));
  }

  return yield* read(schema, text);
});

export const openWorld = (started: Started, options: object) =>
  call(started, Started, "world", options);
