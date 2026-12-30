/**
 * Shared client-side UI state coordinating the App Shell command bar,
 * Activity slide-over sheet, Node Bus Rail selection, and Instance Bus signal trace.
 */
class FleetUiState {
	#search = $state('');
	#selectedNodeId = $state<string | null>(null);
	#focusedInstanceId = $state<string | null>(null);
	#createDialogOpen = $state(false);
	#activityOpen = $state(false);

	get search(): string {
		return this.#search;
	}

	set search(value: string) {
		this.#search = value;
	}

	get selectedNodeId(): string | null {
		return this.#selectedNodeId;
	}

	set selectedNodeId(value: string | null) {
		this.#selectedNodeId = value;
	}

	get focusedInstanceId(): string | null {
		return this.#focusedInstanceId;
	}

	set focusedInstanceId(value: string | null) {
		this.#focusedInstanceId = value;
	}

	get createDialogOpen(): boolean {
		return this.#createDialogOpen;
	}

	set createDialogOpen(value: boolean) {
		this.#createDialogOpen = value;
	}

	get activityOpen(): boolean {
		return this.#activityOpen;
	}

	set activityOpen(value: boolean) {
		this.#activityOpen = value;
	}

	toggleNodeSelection(nodeId: string): void {
		this.#selectedNodeId = this.#selectedNodeId === nodeId ? null : nodeId;
	}

	toggleInstanceFocus(instanceId: string): void {
		this.#focusedInstanceId = this.#focusedInstanceId === instanceId ? null : instanceId;
	}

	openCreateDialog(): void {
		this.#createDialogOpen = true;
	}

	openActivity(): void {
		this.#activityOpen = true;
	}

	clearFilters(): void {
		this.#search = '';
		this.#selectedNodeId = null;
	}
}

export const fleetUi = new FleetUiState();
