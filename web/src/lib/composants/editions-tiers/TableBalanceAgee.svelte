<!--
	Balance âgée : par compte collectif, une ligne par tiers, deux colonnes (débit, crédit) par
	tranche et un solde, tous calculés par le serveur. Débits et crédits ne sont jamais compensés
	(ADR 0033 point 4). Les lignes ouvertes d'un tiers se déplient sur demande (OCA
	`aged_partner_balance_wizard.py:33`, `show_move_line_details`). Les totaux de toute l'édition
	sont dans un tableau à part : les pages chargées ne couvrent pas forcément tous les tiers.
-->
<script lang="ts">
	import type { BalanceAgee } from '#lib/api/editions-tiers.ts';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import {
		grouperParCompte,
		libelleCompte,
		libelleTiers,
		libelleTranche,
		type Annuaire
	} from '#lib/editions-tiers.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		balance: BalanceAgee;
		annuaire: Annuaire;
		regional: Regional;
		/** Affiche les lignes ouvertes de chaque tiers. */
		detail: boolean;
	}

	let { balance, annuaire, regional, detail }: Props = $props();
	const groupes = $derived(grouperParCompte(balance.tiers));
	const titres = $derived(balance.colonnes.map((t) => libelleTranche(t, balance.bornes)));
</script>

{#each groupes as groupe (groupe.compte)}
	<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
	<div class="defilement" role="region" aria-label={`Compte ${groupe.compte}`} tabindex="0">
		<table class="table-edition">
			<caption>{libelleCompte(groupe.compte, annuaire)}</caption>
			<thead>
				<tr>
					<th scope="col" rowspan="2">Tiers</th>
					{#each titres as titre, i (i)}
						<th scope="colgroup" colspan="2" class="num">{titre}</th>
					{/each}
					<th scope="col" rowspan="2" class="num">Solde</th>
				</tr>
				<tr>
					{#each titres as titre, i (i)}
						<th scope="col" class="num">Débit<span class="sr-only"> {titre}</span></th>
						<th scope="col" class="num">Crédit<span class="sr-only"> {titre}</span></th>
					{/each}
				</tr>
			</thead>
			<tbody>
				{#each groupe.elements as t (t.tiers)}
					<tr>
						<th scope="row"><bdi>{libelleTiers(t.tiers, annuaire)}</bdi></th>
						{#each t.colonnes as c, i (i)}
							<td class="num">{afficherMontant(c.debit, regional)}</td>
							<td class="num">{afficherMontant(c.credit, regional)}</td>
						{/each}
						<td class="num">{afficherMontant(t.solde, regional)}</td>
					</tr>
					{#if detail}
						<tr class="detail-lignes">
							<td colspan={balance.colonnes.length * 2 + 2}>
								<table>
									<caption class="sr-only">
										Lignes ouvertes de {libelleTiers(t.tiers, annuaire)}
									</caption>
									<thead>
										<tr>
											<th scope="col">Date</th>
											<th scope="col">Pièce</th>
											<th scope="col">Échéance</th>
											<th scope="col" class="num">Retard (jours)</th>
											<th scope="col">Tranche</th>
											<th scope="col">Sens</th>
											<th scope="col" class="num">Montant</th>
											<th scope="col" class="num">Résiduel</th>
										</tr>
									</thead>
									<tbody>
										{#each t.lignes as l, i (i)}
											<tr class={l.provisoire ? 'ligne-provisoire' : undefined}>
												<td class="cellule">{afficherDate(l.date, regional)}</td>
												<td class="cellule">
													{l.numero ?? traduire('edition_tiers.brouillon')}
												</td>
												<td class="cellule">{afficherDate(l.echeance, regional)}</td>
												<td class="cellule num">{l.retard_jours}</td>
												<td class="cellule">{titres[l.tranche] ?? ''}</td>
												<td class="cellule">{l.sens === 'debit' ? 'Débit' : 'Crédit'}</td>
												<td class="cellule num">{afficherMontant(l.montant, regional)}</td>
												<td class="cellule num">{afficherMontant(l.residuel, regional)}</td>
											</tr>
										{/each}
									</tbody>
								</table>
							</td>
						</tr>
					{/if}
				{/each}
			</tbody>
		</table>
	</div>
{/each}

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="defilement" role="region" aria-label="Totaux de toute l’édition" tabindex="0">
	<table class="table-edition">
		<caption>Totaux de toute l’édition (tous les tiers, pages chargées ou non)</caption>
		<thead>
			<tr>
				<th scope="col" rowspan="2">Compte</th>
				{#each titres as titre, i (i)}
					<th scope="colgroup" colspan="2" class="num">{titre}</th>
				{/each}
				<th scope="col" rowspan="2" class="num">Soldes débiteurs</th>
				<th scope="col" rowspan="2" class="num">Soldes créditeurs</th>
			</tr>
			<tr>
				{#each titres as titre, i (i)}
					<th scope="col" class="num">Débit<span class="sr-only"> {titre}</span></th>
					<th scope="col" class="num">Crédit<span class="sr-only"> {titre}</span></th>
				{/each}
			</tr>
		</thead>
		<tbody>
			{#each balance.comptes as c (c.compte)}
				<tr>
					<th scope="row">{libelleCompte(c.compte, annuaire)}</th>
					{#each c.totaux.colonnes as col, i (i)}
						<td class="num">{afficherMontant(col.debit, regional)}</td>
						<td class="num">{afficherMontant(col.credit, regional)}</td>
					{/each}
					<td class="num">{afficherMontant(c.totaux.soldes_debiteurs, regional)}</td>
					<td class="num">{afficherMontant(c.totaux.soldes_crediteurs, regional)}</td>
				</tr>
			{/each}
		</tbody>
		<tfoot>
			<tr>
				<th scope="row">Totaux</th>
				{#each balance.totaux.colonnes as col, i (i)}
					<td class="num">{afficherMontant(col.debit, regional)}</td>
					<td class="num">{afficherMontant(col.credit, regional)}</td>
				{/each}
				<td class="num">{afficherMontant(balance.totaux.soldes_debiteurs, regional)}</td>
				<td class="num">{afficherMontant(balance.totaux.soldes_crediteurs, regional)}</td>
			</tr>
		</tfoot>
	</table>
</div>
<p class="aide">
	Aucune compensation : les crédits (avoirs, acomptes) restent présentés à part des débits, dans
	chaque tranche.
</p>
