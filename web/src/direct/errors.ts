/** An error the HTTP layer turns into `{error}` with this status. */
export class DirectError extends Error {
  readonly status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}
