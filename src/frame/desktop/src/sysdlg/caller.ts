/** Who asked for a system dialog. Everything here is what the system knows, never what the asking page says. */
export interface SystemDialogCaller {
  /** Keys the "last used folder". */
  id?: string
  /** Shown under the title when another App asked for the dialog; taken from the system's own app list. */
  name?: string
  /** The App instance (`<app id>@<user>`) content is shared or access is given for. */
  app?: string
}
