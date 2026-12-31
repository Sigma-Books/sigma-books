<!--
	Résultat du lot des « élevés » (L4 PR 16c) : succès (nombre validé, déjà validés) ou refus du lot
	entier (`409 lot_refuse`) avec la liste lisible des refus par proposition. Composant de
	**présentation**. Le libellé d'une proposition est une donnée non fiable : du texte, isolé
	(`dir="auto"`) ; les libellés des codes sont ceux de l'interface, jamais ceux du serveur.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { Uuid } from '#lib/api/types.ts';

	interface Refus {
		/** Libellé de la proposition (texte du document ou du modèle) ; `null` si elle n'est plus dans la file. */
		libelle: string | null;
		/** Libellés des codes de refus de cette proposition (un ou plusieurs). */
		motifs: string[];
	}

	interface Props {
		/** Lot accepté : validées et déjà validées (rejeu). */
		succes: { valides: number; deja_valides: number } | null;
		/** Lot refusé : rien n'a été validé. */
		refus: Refus[] | null;
		cabinet: Uuid;
		dossier: Uuid;
		surFermer: () => void;
	}

	let { succes, refus, cabinet, dossier, surFermer }: Props = $props();

	const pluriel = (n: number): string => (n > 1 ? 's' : '');
</script>

{#if succes !== null}
	<div class="message message-succes" role="status" id="resultat-lot" tabindex="-1">
		<p>
			{#if succes.valides > 0}
				{succes.valides} écriture{pluriel(succes.valides)} validée{pluriel(succes.valides)}.
			{:else}
				Aucune écriture nouvelle : le lot était déjà validé.
			{/if}
			{#if succes.deja_valides > 0}
				{succes.deja_valides} proposition{pluriel(succes.deja_valides)} déjà validée{pluriel(
					succes.deja_valides
				)} avant ce lot : rien n’a été écrit pour {succes.deja_valides > 1 ? 'elles' : 'elle'}.
			{/if}
		</p>
		<p>
			<button type="button" class="bouton bouton-secondaire" onclick={surFermer}>Fermer</button>
		</p>
	</div>
{/if}
{#if refus !== null}
	<div class="message message-erreur" role="alert" id="resultat-lot" tabindex="-1">
		<p>
			<strong>Le lot est refusé : aucune écriture n’a été validée.</strong> Propositions refusées, avec
			la première étape qui les refuse :
		</p>
		<ul>
			{#each refus as r, i (i)}
				<li>
					{#if r.libelle !== null}
						<strong class="texte-externe" dir="auto">{r.libelle}</strong>
					{:else}
						<strong>Proposition absente de la file affichée</strong>
					{/if}
					—
					{#each r.motifs as m, j (j)}{j > 0 ? ' ; ' : ''}<span class="texte-externe" dir="auto">
							{m}
						</span>{/each}
				</li>
			{/each}
		</ul>
		<p>
			<a
				href={resolve(`file-validation/?cabinet=${cabinet}&dossier=${dossier}`)}
				data-sveltekit-reload
			>
				Recharger la file
			</a>
			pour retrouver l’état actuel, puis corrigez ou désélectionnez ces propositions.
		</p>
		<p>
			<button type="button" class="bouton bouton-secondaire" onclick={surFermer}>Fermer</button>
		</p>
	</div>
{/if}

<style>
	.texte-externe {
		unicode-bidi: isolate;
		overflow-wrap: anywhere;
	}
</style>
