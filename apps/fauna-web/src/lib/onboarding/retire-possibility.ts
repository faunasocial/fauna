/**
 * The retire page's run controls, painted from the shared
 * `NestRetireMachine`'s answers (`docs/goal/ui/README.md` § Offer only what is
 * possible, rule 6; `docs/goal/behavior/nest-retirement.md`):
 * `retire-retry-button` (`retry_possibility`, absent unless the run stopped on
 * a failed step), `retire-force-server-button` (`force_server_possibility`,
 * absent unless running with the offer standing) and `retire-back-button`
 * (`back_possibility`, absent while a run is in flight with no failed step).
 * The page derives none of it — no "any step failed" scan — and each press
 * asks the same answer first (`retirePressAllowed`). Reference app: tui
 * (`apps/fauna-tui/src/wizard/nest_retire.rs`).
 */
import { paintPossibility, type Possibility } from '../possibility.ts';

export type RetirePaint = ReturnType<typeof paintPossibility>;

/** The wasm `NestRetireMachine`'s three run-control answers, as serde JSON. */
export interface RetireControlAnswers {
  retryPossibilityJson(): string;
  forceServerPossibilityJson(): string;
  backPossibilityJson(): string;
}

export type RetireControl = 'retry' | 'forceServer' | 'back';

/** The control's answer; `null` before the machine exists. */
export function retireControlAnswer(
  r: RetireControlAnswers | null | undefined,
  control: RetireControl,
): Possibility | null {
  if (!r) return null;
  const json =
    control === 'retry'
      ? r.retryPossibilityJson()
      : control === 'forceServer'
        ? r.forceServerPossibilityJson()
        : r.backPossibilityJson();
  return JSON.parse(json) as Possibility;
}

/** The control's paint. With no machine yet nothing is offered (absent): the
 *  loading screen's own Back is the page's escape, not this control's. */
export function retireControlPaint(
  r: RetireControlAnswers | null | undefined,
  control: RetireControl,
): RetirePaint {
  const answer = retireControlAnswer(r, control);
  return answer === null ? { shown: false, disabled: true, reason: null } : paintPossibility(answer);
}

/** Whether the press goes on: asked again at the gesture, a control whose
 *  answer is not possible does nothing (an absent control is not on screen,
 *  so nothing should have pressed it; the machine's own refusal stands
 *  behind it). */
export function retirePressAllowed(
  r: RetireControlAnswers | null | undefined,
  control: RetireControl,
): boolean {
  return retireControlAnswer(r, control)?.state === 'possible';
}
