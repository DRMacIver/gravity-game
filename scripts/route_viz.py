#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = [
#   "matplotlib>=3.8",
#   "numpy>=1.24",
# ]
# ///
"""
Route Visualization — matplotlib charts for transfer analysis.

Generates pork chop heat maps and Pareto frontier charts with a dark theme
matching the game's aesthetic. Used by route_report.py; can also be run
standalone for debugging.

Usage:
    route_viz.py porkchop <json_file> <route_index> <output_png>
    route_viz.py pareto   <json_file> <route_index> <output_png>
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np


# Dark theme matching the game's #0a0a1a background
DARK_THEME = {
    "figure.facecolor": "#0a0a1a",
    "axes.facecolor": "#0a0a1a",
    "axes.edgecolor": "#334455",
    "axes.labelcolor": "#88bbdd",
    "xtick.color": "#667788",
    "ytick.color": "#667788",
    "text.color": "#aaccee",
    "grid.color": "#1a2a3a",
    "grid.alpha": 0.5,
}


def load_survey(json_path: str) -> dict:
    """Load the full survey JSON."""
    with open(json_path) as f:
        return json.load(f)


def load_route(json_path: str, route_index: int) -> dict:
    """Load a specific route from survey JSON."""
    data = load_survey(json_path)
    routes = data["routes"]
    if route_index >= len(routes):
        print(f"Route index {route_index} out of range (have {len(routes)})", file=sys.stderr)
        sys.exit(1)
    return routes[route_index]


def plot_pork_chop(route: dict, output: str) -> None:
    """Generate a departure×arrival heat map colored by fuel cost."""
    porkchop = route.get("porkchop", [])
    if not porkchop:
        print("No pork chop data", file=sys.stderr)
        return

    t_deps = np.array([p["t_dep"] for p in porkchop])
    t_arrs = np.array([p["t_arr"] for p in porkchop])
    fuels = np.array([p["fuel"] for p in porkchop])

    # Convert to days from epoch
    t0 = t_deps.min()
    dep_days = (t_deps - t0) / 86400.0
    arr_days = (t_arrs - t0) / 86400.0

    # Cap fuel at 95th percentile for better color range
    fuel_cap = np.percentile(fuels[np.isfinite(fuels)], 95)
    fuels_capped = np.clip(fuels, 0, fuel_cap)

    with plt.rc_context(DARK_THEME):
        fig, ax = plt.subplots(figsize=(10, 8))

        scatter = ax.scatter(
            dep_days, arr_days,
            c=fuels_capped,
            cmap="plasma_r",
            s=8,
            alpha=0.8,
            edgecolors="none",
        )

        cbar = fig.colorbar(scatter, ax=ax, pad=0.02)
        cbar.set_label("Fuel (kg)", color="#88bbdd")
        cbar.ax.yaxis.set_tick_params(color="#667788")
        plt.setp(cbar.ax.yaxis.get_ticklabels(), color="#667788")

        ax.set_xlabel("Departure (days from epoch)")
        ax.set_ylabel("Arrival (days from epoch)")
        ax.set_title(
            f"Pork Chop: {route['from_name']} → {route['to_name']}",
            color="#aaccee",
            fontsize=14,
        )
        ax.grid(True)

        # Mark transfers on top
        transfers = route.get("all_transfers", [])
        for t in transfers[:5]:
            d = (t.get("wait_time", 0) + t0) / 86400.0  # approximate
            # Actually we need t_dep from the transfer. Skip if not available.
            pass

        fig.tight_layout()
        fig.savefig(output, dpi=150, facecolor=fig.get_facecolor())
        plt.close(fig)
        print(f"  Saved: {output}")


def plot_pareto(route: dict, output: str, fuel_capacity: float = 0) -> None:
    """Generate a fuel-vs-time scatter with Pareto frontier line.

    Uses `direct_transfers` (full porkchop_pipeline Pareto frontier) as the
    primary data source, overlaying `slingshot_transfers` separately.
    """
    direct_transfers = route.get("direct_transfers", [])
    slingshot_transfers = route.get("slingshot_transfers", [])
    combined = list(direct_transfers) + list(slingshot_transfers)

    if not combined:
        print("No transfer data", file=sys.stderr)
        return

    fuels = np.array([t["fuel_required"] for t in combined])
    times = np.array([t["travel_time"] for t in combined]) / 86400.0  # days

    # Compute Pareto frontier
    sorted_idx = np.argsort(fuels)
    pareto_fuel = []
    pareto_time = []
    min_time = float("inf")
    for idx in sorted_idx:
        if times[idx] < min_time:
            min_time = times[idx]
            pareto_fuel.append(fuels[idx])
            pareto_time.append(times[idx])

    affordable = np.array([t.get("affordable", True) for t in combined])
    via = np.array([len(t.get("via_bodies", [])) > 0 for t in combined])

    with plt.rc_context(DARK_THEME):
        fig, ax = plt.subplots(figsize=(10, 6))

        # All points
        direct_mask = ~via & affordable
        sling_mask = via & affordable
        unaff_mask = ~affordable

        if direct_mask.any():
            ax.scatter(
                times[direct_mask], fuels[direct_mask],
                c="#44aaff", s=30, alpha=0.7, label="Direct", edgecolors="none",
            )
        if sling_mask.any():
            ax.scatter(
                times[sling_mask], fuels[sling_mask],
                c="#ff8844", s=40, alpha=0.8, label="Slingshot", marker="^",
                edgecolors="none",
            )
        if unaff_mask.any():
            ax.scatter(
                times[unaff_mask], fuels[unaff_mask],
                c="#554444", s=15, alpha=0.4, label="Unaffordable", edgecolors="none",
            )

        # Pareto line
        if pareto_fuel:
            ax.plot(
                pareto_time, pareto_fuel,
                color="#00ff88", linewidth=2, alpha=0.8, label="Pareto frontier",
            )

        # Ship fuel capacity line
        if fuel_capacity > 0:
            ax.axhline(
                y=fuel_capacity, color="#ff4444", linestyle="--", alpha=0.6,
                label=f"Fuel capacity ({fuel_capacity:.0f} kg)",
            )

        ax.set_xlabel("Travel Time (days)")
        ax.set_ylabel("Fuel Required (kg)")
        ax.set_title(
            f"Pareto: {route['from_name']} → {route['to_name']}",
            color="#aaccee",
            fontsize=14,
        )
        ax.legend(facecolor="#0a0a1a", edgecolor="#334455", labelcolor="#aaccee")
        ax.grid(True)

        fig.tight_layout()
        fig.savefig(output, dpi=150, facecolor=fig.get_facecolor())
        plt.close(fig)
        print(f"  Saved: {output}")


def main() -> int:
    if len(sys.argv) < 4:
        print(__doc__)
        return 1

    cmd = sys.argv[1]
    json_path = sys.argv[2]
    route_index = int(sys.argv[3])
    output = sys.argv[4] if len(sys.argv) > 4 else f"{cmd}_{route_index}.png"

    route = load_route(json_path, route_index)

    if cmd == "porkchop":
        plot_pork_chop(route, output)
    elif cmd == "pareto":
        survey = load_survey(json_path)
        fuel_cap = survey.get("ship", {}).get("fuel_capacity", 0)
        plot_pareto(route, output, fuel_capacity=fuel_cap)
    else:
        print(f"Unknown command: {cmd}", file=sys.stderr)
        return 1

    return 0


if __name__ == "__main__":
    sys.exit(main())
