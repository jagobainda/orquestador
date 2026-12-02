import { useEffect, useId, useState } from "react";

import { api } from "../../api/client";
import type { Stat, StatsFilter } from "../../api/types";
import { useApp } from "../../app/AppContext";
import {
  alertClass,
  buttonClass,
  cardClass,
  fieldClass,
  focusRing,
  useFailure,
} from "../chat/ui";
import {
  FILTERS,
  filterOptions,
  isUnfiltered,
  STAT_COLUMNS,
  statCells,
  statKey,
  STATS_NOTE,
  withFilter,
  type FilterKey,
  type FilterOptions,
} from "./stats";

const FILTER_KEYS = Object.keys(FILTERS) as FilterKey[];

const TABLE_NAME = "Estadísticas por proveedor, modelo y categoría";

export function HistoryPanel() {
  const { dataRevision } = useApp();
  const [filter, setFilter] = useState<StatsFilter>({});
  const [revision, setRevision] = useState(0);
  const [rows, setRows] = useState<Stat[] | null>(null);
  const [options, setOptions] = useState<FilterOptions>(() =>
    filterOptions([]),
  );
  const { message, setMessage, fail } = useFailure();

  useEffect(() => {
    let current = true;
    setMessage(null);
    api
      .stats(filter)
      .then((response) => {
        if (!current) {
          return;
        }
        setRows(response.rows);
        if (isUnfiltered(filter)) {
          setOptions(filterOptions(response.rows));
        }
      })
      .catch(fail);
    return () => {
      current = false;
    };
  }, [filter, revision, dataRevision, setMessage, fail]);

  return (
    <section aria-labelledby="history-title" className={cardClass}>
      <div className="flex flex-wrap items-center justify-between gap-4">
        <h2 id="history-title" className="text-lg font-semibold">
          Histórico
        </h2>
        <button
          type="button"
          className={buttonClass}
          onClick={() => setRevision((value) => value + 1)}
        >
          Actualizar
        </button>
      </div>
      <fieldset className="mt-4 grid gap-4 sm:grid-cols-3">
        <legend className="sr-only">Filtros</legend>
        {FILTER_KEYS.map((key) => (
          <FilterSelect
            key={key}
            name={key}
            value={filter[key] ?? ""}
            options={options[key]}
            onChange={(value) =>
              setFilter((current) => withFilter(current, key, value))
            }
          />
        ))}
      </fieldset>
      {message !== null && (
        <p role="alert" className={`mt-4 ${alertClass}`}>
          {message}
        </p>
      )}
      {rows === null ? (
        <p className="mt-4 text-muted">Cargando estadísticas…</p>
      ) : (
        <StatsTable rows={rows} />
      )}
    </section>
  );
}

function FilterSelect({
  name,
  value,
  options,
  onChange,
}: {
  name: FilterKey;
  value: string;
  options: string[];
  onChange(value: string): void;
}) {
  const id = useId();
  return (
    <div className="flex flex-col gap-2">
      <label htmlFor={id} className="font-semibold">
        {FILTERS[name].label}
      </label>
      <select
        id={id}
        className={fieldClass}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      >
        <option value="">{FILTERS[name].all}</option>
        {options.map((option) => (
          <option key={option} value={option}>
            {option}
          </option>
        ))}
      </select>
    </div>
  );
}

export function StatsTable({ rows }: { rows: Stat[] }) {
  if (rows.length === 0) {
    return (
      <p className="mt-4 text-muted">No hay estadísticas que coincidan.</p>
    );
  }
  return (
    <>
      <div
        role="region"
        aria-label={TABLE_NAME}
        tabIndex={0}
        className={`mt-4 overflow-x-auto rounded-control p-4 inset-shadow-sunken contrast-more:border contrast-more:border-muted ${focusRing}`}
      >
        <table className="w-full text-left text-sm">
          <caption className="sr-only">{TABLE_NAME}</caption>
          <thead>
            <tr>
              {STAT_COLUMNS.map((column) => (
                <th
                  key={column}
                  scope="col"
                  className="px-3 py-2 font-semibold whitespace-nowrap"
                >
                  {column}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => {
              const [provider, ...cells] = statCells(row);
              return (
                <tr key={statKey(row)} className="border-t border-shade">
                  <th
                    scope="row"
                    className="px-3 py-2 font-semibold whitespace-nowrap"
                  >
                    {provider}
                  </th>
                  {cells.map((cell, index) => (
                    <td
                      key={STAT_COLUMNS[index + 1]}
                      className="px-3 py-2 whitespace-nowrap tabular-nums"
                    >
                      {cell}
                    </td>
                  ))}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <p className="mt-3 text-sm text-muted">{STATS_NOTE}</p>
    </>
  );
}
