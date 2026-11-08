import type { LeaderOption } from "../../bindings/LeaderOption";
import { Select } from "../../ui/Select";
import { TextField } from "../../ui/TextField";

interface LeaderFieldProps {
  leaders: readonly LeaderOption[];
  provider: string;
  model: string;
  providerError: string | undefined;
  modelError: string | undefined;
  onProvider: (provider: string) => void;
  onModel: (model: string) => void;
}

/** What a leader option reads as in the list; one that cannot lead says why, in the same line. */
function leaderOptionLabel(option: LeaderOption): string {
  if (!option.installed) {
    return `${option.label} (not installed)`;
  }
  if (!option.supports_tools) {
    return `${option.label} (cannot use Orquestra's tools)`;
  }
  return option.label;
}

/** The leader CLI (the ones that cannot lead stay listed but disabled) and its model. */
export function LeaderField({ leaders, provider, model, providerError, modelError, onProvider, onModel }: LeaderFieldProps) {
  return (
    <>
      <Select
        label="Leader"
        value={provider}
        error={providerError}
        options={leaders.map((option) => ({
          value: option.provider,
          label: leaderOptionLabel(option),
          disabled: !option.installed || !option.supports_tools,
        }))}
        onChange={(event) => {
          onProvider(event.target.value);
        }}
      />
      <TextField
        label="Model"
        font="mono"
        value={model}
        placeholder="the CLI's default"
        spellCheck={false}
        autoComplete="off"
        error={modelError}
        onChange={(event) => {
          onModel(event.target.value);
        }}
      />
    </>
  );
}
