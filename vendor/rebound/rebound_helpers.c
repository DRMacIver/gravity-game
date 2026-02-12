#include "rebound.h"

/* Accessor functions for reb_simulation fields.
 * These avoid needing to mirror the full C struct layout in Rust. */

double reb_helper_get_t(struct reb_simulation* r) { return r->t; }
void reb_helper_set_t(struct reb_simulation* r, double t) { r->t = t; }
unsigned int reb_helper_get_N(struct reb_simulation* r) { return r->N; }
void reb_helper_set_G(struct reb_simulation* r, double g) { r->G = g; }
void reb_helper_set_dt(struct reb_simulation* r, double dt) { r->dt = dt; }
void reb_helper_set_softening(struct reb_simulation* r, double s) { r->softening = s; }
void reb_helper_set_exact_finish_time(struct reb_simulation* r, int v) { r->exact_finish_time = v; }
void reb_helper_set_integrator_ias15(struct reb_simulation* r) { r->integrator = REB_INTEGRATOR_IAS15; }
void reb_helper_set_gravity_compensated(struct reb_simulation* r) { r->gravity = REB_GRAVITY_COMPENSATED; }
void reb_helper_set_N_active(struct reb_simulation* r, int n) { r->N_active = n; }

/* Particle field accessors */
double reb_helper_particle_x(struct reb_simulation* r, int i) { return r->particles[i].x; }
double reb_helper_particle_y(struct reb_simulation* r, int i) { return r->particles[i].y; }
double reb_helper_particle_vx(struct reb_simulation* r, int i) { return r->particles[i].vx; }
double reb_helper_particle_vy(struct reb_simulation* r, int i) { return r->particles[i].vy; }
double reb_helper_particle_m(struct reb_simulation* r, int i) { return r->particles[i].m; }

/* Add a 2D particle (z=0). */
void reb_helper_add_particle(struct reb_simulation* r, double m,
                             double x, double y, double vx, double vy) {
    struct reb_particle p = {0};
    p.m = m;
    p.x = x;
    p.y = y;
    p.vx = vx;
    p.vy = vy;
    reb_simulation_add(r, p);
}

/* Reset a particle's state (position, velocity, acceleration). */
void reb_helper_set_particle_pos_vel(struct reb_simulation* r, int i,
                                     double x, double y, double vx, double vy) {
    r->particles[i].x = x;
    r->particles[i].y = y;
    r->particles[i].z = 0;
    r->particles[i].vx = vx;
    r->particles[i].vy = vy;
    r->particles[i].vz = 0;
    r->particles[i].ax = 0;
    r->particles[i].ay = 0;
    r->particles[i].az = 0;
}
