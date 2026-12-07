<!--
	Comptes de virements internes (585, marque de données) : solde et avertissement du serveur s'il
	n'est pas soldé (il doit revenir à zéro, par le lettrage). Lecture seule.
-->
<script lang="ts">
	import type { Resultat } from '#lib/api/resultat.ts';
	import type { VirementsInternes } from '#lib/api/tresorerie.ts';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';
	import AvertissementsTresorerie from './AvertissementsTresorerie.svelte';

	interface Props {
		virements: Resultat<VirementsInternes>;
		regional: Regional;
	}

	let { virements, regional }: Props = $props();
</script>

<section aria-labelledby="titre-virements">
	<h2 id="titre-virements">Virements internes</h2>
	{#if !virements.ok}
		<MessageErreur
			erreur={virements.erreur}
			contexte="Les virements internes n’ont pas pu être lus."
		/>
	{:else if virements.valeur.comptes.length === 0}
		<p>Aucun compte de virements internes dans le plan de ce dossier.</p>
	{:else}
		<AvertissementsTresorerie avertissements={virements.valeur.avertissements} {regional} />
		<div class="defilement" role="region" aria-label="Comptes de virements internes">
			<table class="table-edition">
				<caption>Comptes de virements internes ({regional.devise})</caption>
				<thead>
					<tr>
						<th scope="col">Compte</th>
						<th scope="col">Intitulé</th>
						<th scope="col" class="num">Solde</th>
					</tr>
				</thead>
				<tbody>
					{#each virements.valeur.comptes as c (c.numero)}
						<tr>
							<td class="mono">{c.numero}</td>
							<td><bdi>{c.intitule}</bdi></td>
							<td class="num">{afficherMontant(c.solde, regional)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</section>
