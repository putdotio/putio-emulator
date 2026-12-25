/** `putemu` refused a call, gave a strange answer or is gone. */
export class PutemuError extends Error {
  override name = "PutemuError";
}
