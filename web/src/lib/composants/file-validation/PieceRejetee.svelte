<!--
	Après un rejet (L4, PR 16b-2) : la pièce est renvoyée au traitement manuel, donc retraitable.
	L'écran le dit et propose « Retraiter la pièce » (`POST …/pieces/{piece}/retraitement`) avec un motif
	obligatoire. Composant de **présentation** : l'état et l'appel sont dans `FileValidation.svelte`.
	Aucune touche de raccourci : le retraitement se déclenche seulement par ce bouton.
-->
<script lang="ts">
	import { MOTIF_ACTION_MAX } from '#lib/api/file-validation.ts';
	import { motifDecisionAdmis } from '#lib/file-validation.ts';

	interface Props {
		/** Le rejet venait d'un rejeu : rien n'a été écrit de plus. */
		rejeu: boolean;
		peutRetraiter: boolean;
		enCours: boolean;
		motif: string;
		surMotif: (texte: string) => void;
		surRetraiter: () => void;
		surFermer: () => void;
	}

	let { rejeu, peutRetraiter, enCours, motif, surMotif, surRetraiter, surFermer }: Props = $props();

	const motifOk = $derived(motifDecisionAdmis(motif));
</script>

<div class="message message-succes" role="status" id="piece-rejetee" tabindex="-1">
	<p>
		{rejeu ? 'Cette proposition était déjà rejetée.' : 'Proposition rejetée.'}
		La pièce est renvoyée au traitement manuel : elle peut être retraitée ou saisie à la main.
	</p>
	{#if peutRetraiter}
		<div class="champ">
			<label for="motif-retraitement">Motif du retraitement (obligatoire)</label>
			<input
				id="motif-retraitement"
				type="text"
				autocomplete="off"
				maxlength={MOTIF_ACTION_MAX}
				value={motif}
				oninput={(e) => surMotif(e.currentTarget.value)}
			/>
		</div>
		<p class="actions">
			<button
				type="button"
				id="bouton-retraiter"
				class="bouton"
				disabled={!motifOk || enCours}
				onclick={surRetraiter}
			>
				Retraiter la pièce
			</button>
			<button type="button" class="bouton bouton-secondaire" onclick={surFermer}>
				Plus tard
			</button>
		</p>
	{:else}
		<p>
			<button type="button" class="bouton bouton-secondaire" onclick={surFermer}>Fermer</button>
		</p>
	{/if}
</div>

<style>
	.actions {
		display: flex;
		flex-wrap: wrap;
		gap: var(--espace-2);
	}
</style>
