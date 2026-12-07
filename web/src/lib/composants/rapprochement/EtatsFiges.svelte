<!--
	États de rapprochement figés du compte (pièces internes, ajout seul), les plus récents d'abord : date, soldes,
	écart et nombre de suspens au moment du figement. Un état figé est un instantané : il ne change jamais,
	même si des pointages ou des relevés sont ajoutés ensuite.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { listerEtatsFiges, type EtatFige } from '#lib/api/rapprochement.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { dateHeure } from '#lib/instants.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		compte: Uuid;
		etats: readonly EtatFige[];
		suivant: string | null;
		regional: Regional;
	}

	let { cabinet, dossier, compte, etats, suivant, regional }: Props = $props();

	// svelte-ignore state_referenced_locally
	let lus = $state<EtatFige[]>([...etats]);
	// svelte-ignore state_referenced_locally
	let curseur = $state<string | null>(suivant);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);

	// La liste est relue quand la page se recharge (un figement vient d'être ajouté).
	$effect(() => {
		lus = [...etats];
		curseur = suivant;
	});

	async function suite(): Promise<void> {
		if (curseur === null || enCours) return;
		enCours = true;
		erreur = null;
		try {
			const p = await listerEtatsFiges(api, cabinet, dossier, compte, curseur);
			const vus = new Set(lus.map((x) => x.id));
			lus = [...lus, ...p.etats.filter((x) => !vus.has(x.id))];
			curseur = p.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}
</script>

<section aria-labelledby="titre-etats-figes">
	<h2 id="titre-etats-figes">États figés</h2>
	{#if erreur}<MessageMetier {erreur} contexte="La liste n’a pas pu être relue." />{/if}
	{#if lus.length === 0}
		<p>Aucun état de rapprochement figé pour ce compte.</p>
	{:else}
		<div class="defilement" role="region" aria-label="États de rapprochement figés">
			<table class="table-edition">
				<caption>États figés ({regional.devise})</caption>
				<thead>
					<tr>
						<th scope="col">Date</th>
						<th scope="col" class="num">Solde relevé</th>
						<th scope="col" class="num">Solde comptable</th>
						<th scope="col" class="num">Écart</th>
						<th scope="col" class="num">Suspens</th>
						<th scope="col">Figé le</th>
					</tr>
				</thead>
				<tbody>
					{#each lus as e (e.id)}
						<tr>
							<th scope="row">{afficherDate(e.date, regional)}</th>
							<td class="num">{afficherMontant(e.solde_releve, regional)}</td>
							<td class="num">{afficherMontant(e.solde_comptable, regional)}</td>
							<td class="num">
								{afficherMontant(e.ecart, regional)}{e.ecart_nul ? ' (nul)' : ''}
							</td>
							<td class="num">{e.suspens_releve} relevé, {e.suspens_comptable} comptabilité</td>
							<td>{dateHeure(e.fige_le, regional)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
		{#if curseur !== null}
			<p>
				<button type="button" class="bouton bouton-secondaire" disabled={enCours} onclick={suite}>
					Charger la suite des états
				</button>
			</p>
		{/if}
	{/if}
</section>
