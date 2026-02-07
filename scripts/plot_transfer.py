#!/usr/bin/env python3
"""Plot transfer trajectories from dump_transfer JSON output."""
import json
import sys
import matplotlib
matplotlib.use('Agg')
import matplotlib.pyplot as plt
import numpy as np

data = json.load(sys.stdin)
au = data["au"]

fig, ax = plt.subplots(1, 1, figsize=(12, 12))
ax.set_aspect('equal')
ax.set_facecolor('#0a0a1a')
fig.patch.set_facecolor('#0a0a1a')

# Draw star
ax.plot(0, 0, 'o', color='yellow', markersize=10, zorder=10)

colors = ['#4488ff', '#44ff88']
for i, orbit in enumerate(data["orbits"]):
    pts = np.array(orbit["points"]) / au
    ax.plot(pts[:, 0], pts[:, 1], '-', color=colors[i], alpha=0.3, linewidth=1)

    cur = np.array(orbit["current"]) / au
    ax.plot(cur[0], cur[1], 'o', color=colors[i], markersize=8, zorder=10)
    ax.annotate(f'{orbit["name"]} (now)', (cur[0], cur[1]),
                textcoords="offset points", xytext=(10, 10),
                color=colors[i], fontsize=9)

    # Future positions
    if "futures" in orbit:
        for fi, fut in enumerate(orbit["futures"]):
            fpos = np.array(fut["pos"]) / au
            ax.plot(fpos[0], fpos[1], 's', color=colors[i], markersize=6, alpha=0.6, zorder=9)
            ax.annotate(f'{fut["label"]}', (fpos[0], fpos[1]),
                        textcoords="offset points", xytext=(8, -12),
                        color=colors[i], fontsize=7, alpha=0.7)

# Transfer trajectories
traj_colors = ['#ff4444', '#ffaa00', '#44ff44', '#ff44ff', '#44ffff', '#ff8844', '#8844ff']
for i, transfer in enumerate(data["transfers"]):
    wps = np.array(transfer["waypoints"]) / au
    color = traj_colors[i % len(traj_colors)]
    ax.plot(wps[:, 0], wps[:, 1], '-', color=color, linewidth=2, alpha=0.8,
            label=f'{transfer["label"]} (dv={transfer["delta_v"]:.0f} m/s, t={transfer["travel_time"]/86400:.0f}d)')
    # Mark start and end
    ax.plot(wps[0, 0], wps[0, 1], 'o', color=color, markersize=6, zorder=11)
    ax.plot(wps[-1, 0], wps[-1, 1], 'x', color=color, markersize=8, markeredgewidth=2, zorder=11)

    # Print endpoint distance
    end_r = np.sqrt(wps[-1, 0]**2 + wps[-1, 1]**2)
    print(f"{transfer['label']}: endpoint at {end_r:.4f} AU, angle {np.degrees(np.arctan2(wps[-1,1], wps[-1,0])):.1f} deg")

ax.legend(loc='upper left', fontsize=9, facecolor='#1a1a2e', edgecolor='#444',
          labelcolor='white')
ax.set_xlabel('X (AU)', color='white')
ax.set_ylabel('Y (AU)', color='white')
ax.set_title('Transfer Trajectories (Lambert solver)', color='white', fontsize=14)
ax.tick_params(colors='white')
for spine in ax.spines.values():
    spine.set_color('#444')
ax.grid(True, alpha=0.1, color='white')

plt.tight_layout()
plt.savefig('/workspaces/gravity-game/transfer_plot.png', dpi=150, facecolor=fig.get_facecolor())
print("Saved to transfer_plot.png")
