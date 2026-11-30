<!--
	Grand livre auxiliaire et relevé de compte : un bloc par compte collectif et tiers (ouverture,
	lignes avec solde cumulé, échéance, résiduel, statut, lettres, totaux, solde final du serveur).
	Un lettrage postérieur à la date de l'édition est marqué (ADR 0033 point 5).
-->
<script lang="ts">
	import type { BlocTiers } from '#lib/api/editions-tiers.ts';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import {
		libelleCompte,
		libelleStatutLigne,
		libelleTiers,
		type Annuaire
	} from '#lib/editions-tiers.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	let {
		blocs,
		annuaire,
		regional
	}: { blocs: BlocTiers[]; annuaire: Annuaire; regional: Regional } = $props();
	const avecPosterieure = $derived(
		blocs.some((b) => b.lignes.some((l) => l.lettres.some((x) => x.posterieure)))
	);
</script>

{#each blocs as bloc (`${bloc.compte}_${bloc.tiers}`)}
	<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
	<div
		class="defilement"
		role="region"
		aria-label={`Compte ${bloc.compte}, ${libelleTiers(bloc.tiers, annuaire)}`}
		tabindex="0"
	>
		<table class="table-edition">
			<caption>
				{libelleCompte(bloc.compte, annuaire)} — <bdi>{libelleTiers(bloc.tiers, annuaire)}</bdi>
			</caption>
			<thead>
				<tr>
					<th scope="col">Date</th>
					<th scope="col">Journal</th>
					<th scope="col">Pièce</th>
					<th scope="col">Libellé</th>
					<th scope="col">Échéance</th>
					<th scope="col" class="num">Débit</th>
					<th scope="col" class="num">Crédit</th>
					<th scope="col" class="num">Solde</th>
					<th scope="col" class="num">Résiduel</th>
					<th scope="col">Statut</th>
					<th scope="col">Lettres</th>
				</tr>
			</thead>
			<tbody>
				<tr class="sous-total">
					<th scope="row" colspan="7">Solde d’ouverture</th>
					<td class="num">{afficherMontant(bloc.solde_ouverture, regional)}</td>
					<td colspan="3"></td>
				</tr>
				{#each bloc.lignes as l, i (i)}
					<tr class={l.provisoire ? 'ligne-provisoire' : undefined}>
						<td>{afficherDate(l.date, regional)}</td>
						<td>{l.journal}</td>
						<td>{l.numero ?? traduire('edition_tiers.brouillon')}</td>
						<td><bdi>{l.libelle}</bdi></td>
						<td>{afficherDate(l.echeance, regional)}</td>
						<td class="num">{afficherMontant(l.debit, regional)}</td>
						<td class="num">{afficherMontant(l.credit, regional)}</td>
						<td class="num">{afficherMontant(l.solde, regional)}</td>
						<td class="num">{afficherMontant(l.residuel, regional)}</td>
						<td>{libelleStatutLigne(l.statut)}</td>
						<td>
							{#each l.lettres as x, j (j)}
								{#if x.posterieure}
									<span
										aria-label={traduire('edition_tiers.lettre_posterieure', { lettre: x.lettre })}
									>
										{x.lettre}*
									</span>
								{:else}
									<span class="lettre">{x.lettre}</span>
								{/if}
							{/each}
						</td>
					</tr>
				{/each}
			</tbody>
			<tfoot>
				<tr>
					<th scope="row" colspan="5">Totaux et solde final</th>
					<td class="num">{afficherMontant(bloc.total_debit, regional)}</td>
					<td class="num">{afficherMontant(bloc.total_credit, regional)}</td>
					<td class="num">{afficherMontant(bloc.solde_final, regional)}</td>
					<td colspan="3"></td>
				</tr>
			</tfoot>
		</table>
	</div>
{/each}
{#if avecPosterieure}
	<p class="aide">{traduire('edition_tiers.legende_posterieure')}</p>
{/if}
