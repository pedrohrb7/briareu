import type { Totals } from "../../bindings/Totals";
import { COST_ESTIMATE_PARTIAL_TITLE, COST_ESTIMATE_TITLE, COST_PARTIAL_TITLE } from "./messages";

/**
 * The tooltip of an orchestration's cost when it is not final (rule 13): the figure is drawn plain,
 * as the prototype does, and this says it is an estimate or a lower bound. `undefined` when final.
 */
export function costTitle(totals: Totals): string | undefined {
  if (totals.cost_is_estimate) {
    return totals.cost_partial ? COST_ESTIMATE_PARTIAL_TITLE : COST_ESTIMATE_TITLE;
  }
  return totals.cost_partial ? COST_PARTIAL_TITLE : undefined;
}
