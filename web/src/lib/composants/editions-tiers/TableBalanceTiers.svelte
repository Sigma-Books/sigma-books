<!-- Balance auxiliaire : une ligne par compte collectif et tiers ; totaux par compte et généraux du serveur (soldes jamais compensés entre tiers). -->
<script lang="ts">
	import type { BalanceAuxiliaire } from '#lib/api/editions-tiers.ts';
	import { afficherMontant, libelleColonne } from '#lib/editions-affichage.ts';
	import { libelleCompte, libelleTiers, type Annuaire } from '#lib/editions-tiers.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	let {
		balance,
		annuaire,
		regional
	}: { balance: BalanceAuxiliaire; annuaire: Annuaire; regional: Regional } = $props();
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="defilement" role="region" aria-label="Balance auxiliaire" tabindex="0">
	<table class="table-edition">
		<caption>Balance auxiliaire à {balance.format} colonnes</caption>
		<thead>
			<tr>
				<th scope="col">Compte</th>
				<th scope="col">Tiers</th>
				{#each balance.colonnes as nom (nom)}
					<th scope="col" class="num">{libelleColonne(nom)}</th>
				{/each}
			</tr>
		</thead>
		<tbody>
			{#each balance.lignes as l (`${l.compte}_${l.tiers}`)}
				<tr>
					<th scope="row">{libelleCompte(l.compte, annuaire)}</th>
					<td><bdi>{libelleTiers(l.tiers, annuaire)}</bdi></td>
					{#each l.valeurs as v, i (i)}
						<td class="num">{afficherMontant(v, regional)}</td>
					{/each}
				</tr>
			{/each}
		</tbody>
	</table>
</div>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="defilement" role="region" aria-label="Totaux de toute l’édition" tabindex="0">
	<table class="table-edition">
		<caption>Totaux de toute l’édition (tous les tiers, pages chargées ou non)</caption>
		<thead>
			<tr>
				<th scope="col">Compte</th>
				{#each balance.colonnes as nom (nom)}
					<th scope="col" class="num">{libelleColonne(nom)}</th>
				{/each}
			</tr>
		</thead>
		<tbody>
			{#each balance.totaux_comptes as c (c.compte)}
				<tr>
					<th scope="row">{libelleCompte(c.compte, annuaire)}</th>
					{#each c.totaux as v, i (i)}
						<td class="num">{afficherMontant(v, regional)}</td>
					{/each}
				</tr>
			{/each}
		</tbody>
		<tfoot>
			<tr>
				<th scope="row">Totaux</th>
				{#each balance.totaux as v, i (i)}
					<td class="num">{afficherMontant(v, regional)}</td>
				{/each}
			</tr>
		</tfoot>
	</table>
</div>
