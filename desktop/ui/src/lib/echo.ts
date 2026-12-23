export class Echoes {
  private sent: string[] = [];

  typed(value: string) {
    this.sent.push(value);
  }

  isEcho(value: string): boolean {
    const echo = this.sent.indexOf(value);
    if (echo >= 0) {
      this.sent.splice(0, echo + 1);
      return true;
    }
    this.sent = [];
    return false;
  }
}
