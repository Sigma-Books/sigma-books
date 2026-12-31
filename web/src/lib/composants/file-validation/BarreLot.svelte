<!--
	Lot des « élevés » (L4 PR 16c ; L4-32 ; ADR 0021, ADR 0039) : sélection, plafond de l'instance et
	confirmation explicite. Composant de **présentation** : l'état et l'appel sont dans
	`FileValidation.svelte`.

	Rien ne part sans le clic de confirmation : jamais au chargement, jamais par un raccourci. La
	confirmation rappelle que la validation est définitive et que le lot est validé en entier ou
	refusé en entier, avec le nombre et le montant (par devise, jamais de somme entre devises).
-->
<script lang="ts">
	import { formaterMontantDevise } from '#lib/montants.ts';
	import type { Regional } from '#lib/regional.ts';
	import type { LotFige } from '#lib/file-validation.ts';

	interface Props {
		regional: Regional;
		nombre: number;
		/** Plafond d'un lot (réglage d'instance, rendu par l'API). */
		plafond: number;
		/** Éligibles laissés de côté par « tout sélectionner » faute de place. */
		laissees: number;
		eligibles: number;
		enCours: boolean;
		/**
		 * Lot **figé** à l'ouverture de la confirmation (`null` : pas de confirmation). Le nombre et
		 * le montant affichés, et ce qui part, sont exactement cette copie.
		 */
		fige: LotFige | null;
		/** Message visible : lot impossible à proposer, ou confirmation fermée parce que la file a changé. */
		message: string | null;
		surToutSelectionner: () => void;
		surToutDeselectionner: () => void;
		surDemander: () => void;
		surConfirmer: () => void;
		surAnnuler: () => void;
	}

	let {
		regional,
		nombre,
		plafond,
		laissees,
		eligibles,
		enCours,
		fige,
		message,
		surToutSelectionner,
		surToutDeselectionner,
		surDemander,
		surConfirmer,
		surAnnuler
	}: Props = $props();

	const confirmation = $derived(fige !== null);
	const pluriel = (n: number): string => (n > 1 ? 's' : '');
</script>

<div
	class="barre-lot"
	inert={confirmation}
	role="group"
	aria-label="Validation par lot des propositions de niveau élevé"
>
	<p class="detail" id="etat-lot" role="status" aria-live="polite">
		{nombre} proposition{pluriel(nombre)} sélectionnée{pluriel(nombre)} ({plafond} au plus par lot, réglage
		de l’instance). {eligibles} éligible{pluriel(eligibles)} au lot dans cette liste.
		{#if laissees > 0}
			{laissees} éligible{pluriel(laissees)} de plus n’{laissees > 1 ? 'ont' : 'a'} pas pu être sélectionnée{pluriel(
				laissees
			)} : le lot est limité à {plafond}.
		{/if}
	</p>
	<p class="actions">
		<button
			type="button"
			class="bouton bouton-secondaire"
			disabled={eligibles === 0 || enCours || confirmation}
			onclick={surToutSelectionner}
		>
			Sélectionner les élevés éligibles
		</button>
		<button
			type="button"
			class="bouton bouton-secondaire"
			disabled={nombre === 0 || enCours || confirmation}
			onclick={surToutDeselectionner}
		>
			Tout désélectionner
		</button>
		<button
			type="button"
			id="bouton-lot"
			class="bouton"
			aria-expanded={confirmation}
			aria-controls="confirmation-lot"
			disabled={nombre === 0 || nombre > plafond || enCours || confirmation}
			onclick={surDemander}
		>
			Valider le lot…
		</button>
	</p>
	{#if message !== null}
		<p class="message message-avertissement" role="alert">{message}</p>
	{/if}
	{#if nombre > plafond}
		<p class="message message-avertissement" role="alert">
			Un lot compte {plafond} proposition{pluriel(plafond)} au plus : désélectionnez-en.
		</p>
	{/if}
</div>

{#if fige !== null}
	<div
		class="message message-avertissement"
		role="alertdialog"
		aria-modal="true"
		id="confirmation-lot"
		tabindex="-1"
		aria-labelledby="titre-lot"
		aria-describedby="detail-lot"
	>
		<p id="titre-lot">
			<strong>
				Valider définitivement {fige.nombre} écriture{pluriel(fige.nombre)}
				{#each fige.total.montants as m, i (m.devise)}{i === 0 ? ' pour un total de ' : ' et '}<span
						class="num"
					>
						{formaterMontantDevise(m.total, { ...regional, devise: m.devise })}
					</span>{/each}
				?
			</strong>
		</p>
		<p id="detail-lot">
			La validation est <strong>définitive</strong> : une écriture validée ne se corrige que par une
			contre-passation. Le lot est <strong>tout ou rien</strong> : si une seule proposition est refusée,
			aucune n’est validée. Une ré-authentification peut vous être demandée. Échap ferme cette confirmation
			sans rien valider.
		</p>
		<p class="actions">
			<button
				type="button"
				id="bouton-confirmer-lot"
				class="bouton"
				disabled={enCours || fige.nombre === 0 || fige.nombre > plafond}
				onclick={surConfirmer}
			>
				Oui, valider définitivement le lot
			</button>
			<button type="button" class="bouton bouton-secondaire" onclick={surAnnuler}> Annuler </button>
		</p>
	</div>
{/if}

<style>
	.actions {
		display: flex;
		flex-wrap: wrap;
		gap: var(--espace-2);
	}

	.num {
		font-variant-numeric: tabular-nums;
	}
</style>
