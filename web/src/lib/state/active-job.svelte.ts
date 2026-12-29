import type { JobSummary } from '$lib/api/generated/types.gen';

export interface ActiveFleetJob {
	job: JobSummary;
	instanceName: string;
}

/**
 * Shared client-side active job banner state for the Fleet overview page (`/`).
 * Allows terminal `archive_instance` jobs triggered from `/instances/[id]` to hand off
 * seamlessly to `/` after navigation so the Download ZIP action remains immediately accessible.
 */
class FleetActiveJobState {
	#current = $state<ActiveFleetJob | null>(null);

	get current(): ActiveFleetJob | null {
		return this.#current;
	}

	set(next: ActiveFleetJob | null): void {
		this.#current = next;
	}

	updateJob(job: JobSummary): void {
		if (this.#current && this.#current.job.id === job.id) {
			this.#current = { ...this.#current, job };
		}
	}

	clear(): void {
		this.#current = null;
	}
}

export const fleetActiveJob = new FleetActiveJobState();
