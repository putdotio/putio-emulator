import { spawn } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { once } from "node:events";
import { createInterface } from "node:readline";

import { Cause, Effect, Exit } from "effect";

import {
  Done,
  Faults,
  Log,
  Records,
  Released,
  call,
  openWorld,
  readStarted,
} from "./control.ts";
import type { Started } from "./control.ts";
import { PutilatorError } from "./error.ts";
import { findProgram } from "./program.ts";
import type { Fault, Effect as FaultEffect, Situation, SituationName } from "./situation.ts";

export { PutilatorError };

export type { Fault, FaultEffect, Situation, SituationName };

export type {
  OwnFamily,
  OwnFamilyInvite,
  OwnFamilyMember,
  OwnFeed,
  OwnFile,
  OwnLastPayment,
  OwnPayment,
  OwnPaymentPlan,
  OwnPlan,
  OwnPlanType,
  OwnRefund,
  OwnSubscription,
} from "./situation.ts";

/** The made-up account of every world. */
export const account = {
  mail: "robin@example.com",
  password: "putilator-password",
  recoveryCode: "code-0001",
  resetKey: "putilator-reset-key",
  twoFactorCode: "123456",
  username: "robin",
} as const;

type Options = {
  /** Signs in every device without `approve`. */
  approveCodes?: boolean;
  /** Keeps whole requests for `records`. */
  record?: boolean;
};

export type WorldOptions = Options & { situation?: Situation | SituationName };

export type StartOptions = Options & {
  /** Without it, `putilator` takes a free one. */
  port?: number;
  /** The path of another `putilator`, such as one from Homebrew. */
  program?: string;
  /** A name or the path of a JSON file. */
  situation?: SituationName | (string & {});
};

/** Options for one fault. A number is `times`. */
export type FaultOptions = Pick<Fault, "file" | "segment" | "times" | "retry_after_seconds">;

export type ActiveFault = {
  /** How many requests it changed. */
  readonly acted: number;
  /** What the fault does. */
  readonly effect: FaultEffect;
  readonly file: number | null;
  readonly operation: string;
  readonly retry_after_seconds?: number;
  readonly segment: number | null;
  readonly times: number | null;
  /** How many requests it holds now. */
  readonly waiting: number;
};

/** One request, without tokens, bodies and the values of options. */
export type LoggedRequest = {
  /** What a fault did to it so far. A cut can come after the entry. */
  readonly fault: FaultEffect | null;
  /** What the address names: a file, a folder or something else with an ID. */
  readonly file: number | null;
  readonly method: string;
  readonly number: number;
  readonly operation: string | null;
  readonly path: string;
  readonly segment: number | null;
  /** Nothing when no reply went out. A reply that a fault cut or lost has one. */
  readonly status: number | null;
  /** `putilator` could not answer it or ignored a part of it. */
  readonly unknown: boolean;
  readonly unknown_options: ReadonlyArray<string>;
};

/** One request with its fields. */
export type RecordedRequest = {
  readonly authorization: string | null;
  /** Why the body is not here. */
  readonly body_missing: string | null;
  readonly form: Readonly<Record<string, string>>;
  readonly json: unknown;
  readonly method: string;
  readonly path: string;
  readonly query: Readonly<Record<string, string>>;
};

/** One put.io with its own port, token and data. */
export type World = {
  readonly url: string;
  /** Signed in from the start. */
  readonly token: string;
  /** Plays the first video in a browser. */
  readonly video: string | null;
  /** Signs in the device that shows this code. */
  approve(code: string): Promise<void>;
  /** Stops the clock at this time. */
  setClock(now: Date | string): Promise<void>;
  /**
   * Breaks the replies of one operation, or only those for one file or segment. It replaces
   * the faults that act only where this one acts too.
   */
  fault(operation: string, effect: FaultEffect, options?: number | FaultOptions): Promise<void>;
  faults(): Promise<ReadonlyArray<ActiveFault>>;
  /** Lets held requests go on and says how many there were. */
  release(operation: string): Promise<number>;
  clearFaults(): Promise<void>;
  /** Refuses every link to a file so far, also `video`. The account gets a new download token. */
  expireLinks(): Promise<void>;
  /** The requests so far. Fails when `putilator` no longer has all of them. */
  log(): Promise<ReadonlyArray<LoggedRequest>>;
  /** Like `log`, with fields. The world needs `record`. */
  records(): Promise<ReadonlyArray<RecordedRequest>>;
  /** Starts this world again with the same address and token. */
  reset(): Promise<void>;
};

export type OpenedWorld = World &
  AsyncDisposable & {
    /** Ends this world and frees its port. */
    close(): Promise<void>;
  };

export type Putilator = World &
  AsyncDisposable & {
    /** Makes another world in the same `putilator`. */
    openWorld(options?: WorldOptions): Promise<OpenedWorld>;
    /** Ends `putilator` with all of its worlds. */
    stop(): Promise<void>;
  };

const whole = <A>({ dropped, requests }: { dropped: number; requests: ReadonlyArray<A> }) =>
  dropped > 0
    ? Effect.fail(new PutilatorError(`putilator dropped ${dropped} requests. Reset it more often`))
    : Effect.succeed(requests);

/** An error shows the line of the test that made the call. */
const run = async <A>(effect: Effect.Effect<A, PutilatorError>): Promise<A> => {
  const exit = await Effect.runPromiseExit(effect);

  if (Exit.isSuccess(exit)) {
    return exit.value;
  }

  const error = Cause.squash(exit.cause);

  if (error instanceof Error) {
    Error.captureStackTrace(error, run);
  }

  throw error;
};

const control = (started: Started) => {
  const change = (name: string, body: object = {}) =>
    run(Effect.asVoid(call(started, Done, name, body)));

  const world: World = {
    url: started.url,
    token: started.token,
    video: started.video,
    approve: (code) => change("approve", { code }),
    setClock: (now) =>
      change("clock", { now: typeof now === "string" ? now : now.toISOString() }),
    fault: (operation, effect, options) =>
      change("fault", {
        ...(typeof options === "number" ? { times: options } : options),
        effect,
        operation,
      }),
    faults: () =>
      run(call(started, Faults, "fault").pipe(Effect.map(({ faults }) => faults))),
    release: (operation) =>
      run(
        call(started, Released, "fault/release", { operation }).pipe(
          Effect.map(({ released }) => released),
        ),
      ),
    clearFaults: () => change("fault/clear"),
    expireLinks: () => change("links/expire"),
    log: () => run(call(started, Log, "log").pipe(Effect.flatMap(whole))),
    records: () => run(call(started, Records, "records").pipe(Effect.flatMap(whole))),
    reset: () => change("reset"),
  };

  return { change, world };
};

const opened = (started: Started, hasEnded: () => boolean): OpenedWorld => {
  const { change, world } = control(started);
  let isClosed = false;

  const close = async () => {
    await change("close");
    isClosed = true;
  };

  return {
    ...world,
    close,
    [Symbol.asyncDispose]: async () => {
      if (!isClosed && !hasEnded()) {
        await close();
      }
    },
  };
};

/** The first line of `putilator` says how to use it. */
const firstLine = (child: ChildProcess, program: string) =>
  Effect.callback<string, PutilatorError>((resume) => {
    const fail = (message: string, cause?: unknown) =>
      resume(Effect.fail(new PutilatorError(message, { cause })));

    child.once("error", (cause) => fail(`cannot start ${program}`, cause));
    child.once("exit", (code) => fail(`putilator ended at its start with exit code ${code}`));

    if (child.stdout) {
      // It goes on to read, because `putilator` waits when nobody takes its output.
      createInterface({ input: child.stdout }).once("line", (line) => resume(Effect.succeed(line)));
    }
  });

/** Starts `putilator` and waits until it answers. It also ends when this process exits. */
export const startPutilator = async (options: StartOptions = {}): Promise<Putilator> => {
  const program = options.program ?? findProgram();

  const args = [
    "--json",
    "--port",
    String(options.port ?? 0),
    "start",
    ...(options.approveCodes ? ["--approve-codes"] : []),
    ...(options.record ? ["--record"] : []),
    ...(options.situation === undefined ? [] : ["--situation", options.situation]),
  ];

  const child = spawn(program, args, { stdio: ["ignore", "pipe", "inherit"] });
  const kill = () => child.kill();
  process.once("exit", kill);

  for (const end of ["error", "exit"]) {
    child.once(end, () => process.off("exit", kill));
  }

  const started = await run(
    firstLine(child, program).pipe(
      Effect.flatMap(readStarted),
      Effect.tapError(() => Effect.sync(kill)),
    ),
  );

  const hasEnded = () => child.exitCode !== null || child.signalCode !== null;

  const stop = async () => {
    if (!hasEnded()) {
      const ended = once(child, "exit");
      kill();
      await ended;
    }
  };

  return {
    ...control(started).world,
    openWorld: async ({ approveCodes = false, record = false, situation } = {}) =>
      opened(
        await run(openWorld(started, { approve_codes: approveCodes, record, situation })),
        hasEnded,
      ),
    stop,
    [Symbol.asyncDispose]: stop,
  };
};
